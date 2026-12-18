import {test} from "node:test";
import assert from "node:assert/strict";
import {setupDocumentReview, describeReview} from "../document-review.mjs";

const settle = () => new Promise(resolve => setImmediate(resolve));
function fixture(t) {
    const old = globalThis.document;
    const nodes = new Map();
    function createElement(tag) {
        return {tag, children:[], addEventListener(type, fn) { this[type] = fn; },
            showModal() {this.open = true;}, close(){this.open = false;},
            focus() {document.activeElement = this;},
            append(...items) {this.children.push(...items);},
            replaceChildren() {this.children = [];}};
    }
    const get = id => {
        if (!nodes.has(id)) nodes.set(id, createElement("button"));
        return nodes.get(id);
    };
    globalThis.document = {createElement, getElementById:get};
    t.after(() => globalThis.document = old);
    return get;
}
for (const provider of ["codex","cursor"]) {
    test(provider + " review requires consent, stops on Escape, and resumes", async t => {
        const get = fixture(t);
        const source = {scope:2, chatId:4, path:"root-0/test.md", revision:"v1", provider, destination:provider};
        const calls = [];
        let saved = false;
        let reject;
        setupDocumentReview({context:()=>source, status:assert.fail, invoke:async (cmd,args) => {
            if (cmd === "stop_document_review") return reject(new Error("cancelled"));
            assert.equal(args.request.provider, provider);
            const action = args.request.action;
            calls.push(action);
            if (action === "start") {
                saved = true;
                return new Promise((_, no) => {reject = no;});
            }
            const done = action === "resume";
            return {binding:"id",saved,summary:{
                resumable:!done, completed:done?1:0,total:1,processed_bytes:done?5:0,total_bytes:5,
                partial:true, findings:[],unresolved:["Annex A"],omissions:done?[]:[[0,"failed",{start:0,end:5}]],
            }};
        }});
        get("document-review-open").click();
        await settle();
        assert.deepEqual(calls,["inspect"]);
        assert.ok(get("review-disclosure").textContent.includes(provider));
        get("review-start").click();
        assert.equal(document.activeElement,get("review-stop"));
        get("document-review").cancel({preventDefault(){}});
        await settle();
        assert.match(get("review-status").textContent,/Stopped.*Partial result/);
        assert.equal(get("review-report").children[0].tag,"details");
        assert.equal(document.activeElement,get("review-resume"));
        await get("review-resume").click();
        assert.deepEqual(calls,["inspect","start","inspect","resume"]);
        assert.match(get("review-status").textContent,/Partial result. Processing complete/);
        assert.equal(get("review-resume").hidden,true);
        get("document-review").cancel({preventDefault(){}});
        assert.equal(document.activeElement,get("document-review-open"));
    });
}
test("full processing does not imply accuracy", () => {
    const text=describeReview({total:2,completed:2,partial:false,total_bytes:4,processed_bytes:4});
    assert.match(text,/Processing complete/);
    assert.doesNotMatch(text,/Partial result/);
    assert.match(text,/inaccurate/);
});

test("desktop controls have unique IDs across review and proposal dialogs", async () => {
    const {readFile} = await import("node:fs/promises");
    const html = await readFile(new URL("../web/index.html", import.meta.url), "utf8");
    const ids = [...html.matchAll(/\sid="([^"]+)"/g)].map(match => match[1]);
    assert.deepEqual(ids.filter((id,i) => ids.indexOf(id) !== i), []);
    assert.ok(ids.includes("document-review-close") && ids.includes("review-close"));
});

test("saved report opens without a new provider batch and navigates to the original document", async t => {
    const get=fixture(t);
    const evidence={revision:"r",start:0,end:3};
    let clicked, attached;
    setupDocumentReview({context:()=>null,savedContext:()=>({scope:1,chatId:2,provider:"codex"}),
        onDiscuss:(_,item)=>attached=item.id,revealCitation:s=>clicked=s,invoke:async cmd=>{
            assert.equal(cmd,"saved_document_review");
            return {path:"original.md",revision:"r",summary:{completed:1,total:1,processed_bytes:3,total_bytes:3,
                omissions:[],unresolved:[],findings:[{finding:{quote:"abc",note:"check"},batches:[0],evidence:[evidence]}]}};
        }});
    await get("saved-review").click();
    assert.equal(get("review-start").hidden,true);
    const row=get("review-report").children.find(n=>n.tag==="article");
    row.children.find(n=>n.tag==="button").click();
    assert.deepEqual(clicked,{path:"original.md",evidence});
    await get("saved-review").click();
    get("review-report").children.find(n=>n.textContent==="Discuss entire report").click();
    assert.equal(attached,"all");
});

test("finding status is local, scoped and reversible on error", async t => {
    const get=fixture(t);
    const calls=[];
    const item={id:"f",finding:{note:"risk",quote:"clause"},batches:[0]};
    setupDocumentReview({savedContext:()=>({scope:1,chatId:2,provider:"codex"}),
        invoke:async (cmd,args)=>{
            assert.equal(cmd,"saved_document_review");
            if(args.change) {
                calls.push(args.change);
                if(calls.length>1) throw Error("Review changed");
            }
            return {summary:{review_id:"r",completed:1,total:1,processed_bytes:3,total_bytes:3,
                omissions:[],unresolved:[],findings:[item]}};
        }});
    await get("saved-review").click();
    const row=get("review-report").children.find(n=>n.tag==="article");
    const select=row.children.find(n=>n.tag==="label").children[0];
    assert.equal(select.value,"open");
    select.value="resolved";
    await select.change();
    assert.deepEqual(calls[0],{review_id:"r",finding_id:"f",status:"resolved"});
    select.value="dismissed";
    await select.change();
    assert.equal(select.value,"resolved");
    assert.equal(document.activeElement,select);
});

test("Open follows the current passage directly below the historical quote", async t => {
    const get=fixture(t);
    const evidence={revision:"new",start:7,end:16};
    const original={revision:"old",start:1,end:3};
    const finding={note:"risk",quote:"old clause"};
    let clicked;
    setupDocumentReview({savedContext:()=>({scope:1,chatId:2,provider:"codex"}),
        revealCitation:value=>clicked=value, invoke:async()=>({
            path:"contract.md",historical:true,locations:{a:[evidence]},
            summary:{completed:1,total:1,processed_bytes:3,total_bytes:3,omissions:[],unresolved:[],
                findings:["a","b"].map(id=>({id,finding,batches:[0],evidence:[original]}))}
        })});
    await get("saved-review").click();
    const [available,missing]=get("review-report").children.filter(n=>n.tag==="article");
    assert.equal(available.children[1].textContent,"old clause");
    assert.equal(available.children[2].textContent,"Open");
    assert.equal(available.children[4].textContent,"Amend");
    assert.equal(missing.children[2].disabled,true);
    assert.ok(!available.children.some(n=>n.textContent.includes("Source batches")));
    available.children[2].click();
    assert.deepEqual(clicked,{path:"contract.md",evidence});
});
