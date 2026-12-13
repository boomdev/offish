//! Validate the syntax and self-contained resource policy for print stylesheets.

use cssparser::{
    AtRuleParser, BasicParseErrorKind, CowRcStr, DeclarationParser, ParseError, ParseErrorKind,
    Parser, ParserInput, ParserState, QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser,
    StyleSheetParser, Token,
};
use std::io;

type CssResult<'i, T> = Result<T, ParseError<'i, &'static str>>;
const INVALID: &str = "The stylesheet contains malformed CSS.";
const DEPENDENCY: &str = "The stylesheet has an external dependency. Use a self-contained print CSS file without imports, URLs, or font files.";

pub(crate) fn validate(bytes: &[u8]) -> io::Result<Vec<String>> {
    if bytes.starts_with(b"%PDF-") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "A PDF is a rendered file and cannot be used as a template. Choose a .css print stylesheet.",
        ));
    }
    let text = std::str::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or_else(|| invalid("Choose a UTF-8 CSS print stylesheet."))?;
    let text = text.trim_start_matches('\u{feff}');
    let mut source = ParserInput::new(text);
    let mut input = Parser::new(&mut source);
    // Inspect nested tokens before the structural parser applies CSS error recovery.
    let start = input.state();
    scan(&mut input, 0).map_err(css_error)?;
    input.reset(&start);
    if !rules(&mut input).map_err(css_error)? {
        return Err(invalid(
            "The stylesheet needs at least one print or style rule with a declaration.",
        ));
    }
    Ok(vec![
        "The print stylesheet controls typography, spacing, and page rules. External files and network content are not loaded.".into(),
    ])
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn css_error(error: ParseError<'_, &'static str>) -> io::Error {
    let message = match error.kind {
        ParseErrorKind::Custom(message) => message,
        ParseErrorKind::Basic(_) => INVALID,
    };
    invalid(format!("{message} Line {}.", error.location.line + 1))
}

fn scan<'i>(input: &mut Parser<'i, '_>, depth: usize) -> CssResult<'i, ()> {
    if depth >= 64 {
        return Err(input.new_custom_error("The stylesheet exceeds the nesting limit."));
    }
    while !input.is_exhausted() {
        let token = input.next()?.clone();
        let blocked = match &token {
            Token::UnquotedUrl(_) | Token::BadUrl(_) => true,
            Token::AtKeyword(name) => ["import", "font-face", "namespace"]
                .iter()
                .any(|blocked| name.eq_ignore_ascii_case(blocked)),
            Token::Function(name) => [
                "url",
                "src",
                "image",
                "image-set",
                "-webkit-image-set",
                "expression",
            ]
            .iter()
            .any(|blocked| name.eq_ignore_ascii_case(blocked)),
            Token::Ident(name) => name.eq_ignore_ascii_case("-moz-binding"),
            _ => false,
        };
        if blocked {
            return Err(input.new_custom_error(DEPENDENCY));
        }
        if matches!(&token, Token::AtKeyword(name) if name.eq_ignore_ascii_case("charset")) {
            return Err(input
                .new_custom_error("Save the stylesheet as UTF-8 without an @charset directive."));
        }
        let close = match token {
            Token::Function(_) | Token::ParenthesisBlock => Some(')'),
            Token::SquareBracketBlock => Some(']'),
            Token::CurlyBracketBlock => Some('}'),
            _ if token.is_parse_error() => return Err(input.new_custom_error(INVALID)),
            _ => None,
        };
        if let Some(close) = close {
            let end = input.parse_nested_block(|nested| {
                scan(nested, depth + 1)?;
                nested.skip_whitespace();
                Ok(nested.position())
            })?;
            if !input.slice_from(end).ends_with(close) {
                return Err(input.new_custom_error(INVALID));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Context {
    Rules,
    Page,
    Declarations,
}

struct Syntax {
    context: Context,
}

fn rules<'i>(input: &mut Parser<'i, '_>) -> CssResult<'i, bool> {
    let mut syntax = Syntax {
        context: Context::Rules,
    };
    let mut usable = false;
    for rule in StyleSheetParser::new(input, &mut syntax) {
        usable |= rule.map_err(|(error, _)| error)?;
    }
    Ok(usable)
}

fn body<'i>(input: &mut Parser<'i, '_>, context: Context) -> CssResult<'i, bool> {
    let mut syntax = Syntax { context };
    let mut usable = false;
    for item in RuleBodyParser::new(input, &mut syntax) {
        usable |= item.map_err(|(error, _)| error)?;
    }
    Ok(usable)
}

impl<'i> QualifiedRuleParser<'i> for Syntax {
    type Prelude = ();
    type QualifiedRule = bool;
    type Error = &'static str;

    fn parse_prelude<'t>(&mut self, input: &mut Parser<'i, 't>) -> CssResult<'i, ()> {
        input.next()?;
        while !input.is_exhausted() {
            input.next()?;
        }
        Ok(())
    }

    fn parse_block<'t>(
        &mut self,
        _: (),
        _: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> CssResult<'i, bool> {
        body(input, Context::Declarations)
    }
}

impl<'i> DeclarationParser<'i> for Syntax {
    type Declaration = bool;
    type Error = &'static str;

    fn parse_value<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
        _: &ParserState,
    ) -> CssResult<'i, bool> {
        let custom = name.starts_with("--");
        let mut has_value = false;
        while !input.is_exhausted() {
            if input.try_parse(cssparser::parse_important).is_ok() {
                input.expect_exhausted()?;
                break;
            }
            if matches!(
                input.next()?,
                Token::Colon | Token::CurlyBracketBlock | Token::Delim('!')
            ) && !custom
            {
                return Err(input.new_custom_error(INVALID));
            }
            has_value = true;
        }
        if !custom && !has_value {
            return Err(input.new_custom_error(INVALID));
        }
        Ok(!custom)
    }
}

impl<'i> AtRuleParser<'i> for Syntax {
    type Prelude = Context;
    type AtRule = bool;
    type Error = &'static str;

    fn parse_prelude<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
    ) -> CssResult<'i, Context> {
        let lower = name.to_ascii_lowercase();
        let context = match (self.context, lower.as_str()) {
            (Context::Rules, "page") => Context::Page,
            (Context::Rules, "media" | "supports" | "layer") => Context::Rules,
            (Context::Rules, "counter-style") => Context::Declarations,
            (
                Context::Page,
                "top-left-corner"
                | "top-left"
                | "top-center"
                | "top-right"
                | "top-right-corner"
                | "bottom-left-corner"
                | "bottom-left"
                | "bottom-center"
                | "bottom-right"
                | "bottom-right-corner"
                | "left-top"
                | "left-middle"
                | "left-bottom"
                | "right-top"
                | "right-middle"
                | "right-bottom",
            ) => Context::Declarations,
            _ => return Err(input.new_error(BasicParseErrorKind::AtRuleInvalid(name))),
        };
        while !input.is_exhausted() {
            input.next()?;
        }
        Ok(context)
    }

    fn parse_block<'t>(
        &mut self,
        context: Context,
        _: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> CssResult<'i, bool> {
        if context == Context::Rules {
            rules(input)
        } else {
            body(input, context)
        }
    }
}

impl<'i> RuleBodyItemParser<'i, bool, &'static str> for Syntax {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::validate;

    #[test]
    fn requires_css_rules_with_declarations() {
        for text in [
            "plain text, no CSS rules",
            "h1 {}",
            "h1 { color }",
            "h1 { color: ; }",
            "h1 { color: !important; }",
            "h1 { color: { red }; }",
            "h1 { color: red",
            "h1 { color: red background: blue; }",
            "@page { @top-center { content: 'Report'; }",
        ] {
            assert!(validate(text.as_bytes()).is_err(), "accepted {text}");
        }
    }

    #[test]
    fn accepts_self_contained_print_rules_and_media_queries() {
        assert!(
            validate(
                br#"
            @page :first {
                size: Letter;
                @top-center { content: "Report " counter(page); }
            }
            @media print { h1, h2 { color: rgb(10 20 30); } }
            p:after { content: "Examples of @import and url()"; }
        "#
            )
            .is_ok()
        );
    }
}
