//! Application data stays outside search results, attachments and research.
//! Keep both paths (including storage yet to be created) and live file identities.
use super::{identity, invalid, open};
use crate::platform::{self, MetadataExt, Stat};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub(super) struct PrivatePaths {
    paths: Vec<PathBuf>,
    ids: Vec<(u64, u64)>,
}

impl PrivatePaths {
    pub(super) fn new(private: &[PathBuf]) -> Self {
        let paths: Vec<_> = private
            .iter()
            .filter_map(|path| resolved_location(path))
            .collect();
        let ids = paths
            .iter()
            .filter_map(|path| platform::stat_path(path).ok())
            .map(|stat| identity(&stat))
            .collect();
        Self { paths, ids }
    }

    pub(super) fn contains(&self, path: &Path, stat: &Stat) -> bool {
        self.paths.iter().any(|private| path.starts_with(private)) || self.matches(stat)
    }

    pub(super) fn matches(&self, stat: &Stat) -> bool {
        self.ids.contains(&identity(stat))
    }

    pub(super) fn overlaps(&self, path: &Path) -> bool {
        self.paths
            .iter()
            .any(|private| path.starts_with(private) || private.starts_with(path))
    }

    pub(super) fn relative_to(&self, root: &Path) -> Vec<PathBuf> {
        self.paths
            .iter()
            .filter_map(|path| path.strip_prefix(root).ok().map(Path::to_owned))
            .collect()
    }
}

pub(super) fn resolved_location(path: &Path) -> Option<PathBuf> {
    // Exclude app storage even if it is created after the scan starts.
    path.ancestors().find_map(|ancestor| {
        let canonical = crate::platform::canonicalize(ancestor).ok()?;
        // Joining an empty suffix adds a directory separator to a regular file.
        if ancestor == path {
            Some(canonical)
        } else {
            Some(canonical.join(path.strip_prefix(ancestor).ok()?))
        }
    })
}

/// Open once, validate that handle and bound the read even if the file grows.
pub(super) fn read_private_record<T: serde::de::DeserializeOwned>(
    path: &Path,
    limit: u64,
) -> io::Result<Option<T>> {
    let file = match open(path, false) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let stat = platform::stat(&file)?;
    if !stat.is_file() || stat.nlink() != 1 || stat.len() > limit || !platform::private(&file)? {
        return Err(invalid("Recovery storage is unavailable or invalid."));
    }
    let mut reader = io::BufReader::new(file.take(limit + 1));
    let record = serde_json::from_reader(&mut reader)?;
    if reader.get_ref().limit() == 0 {
        return Err(invalid("The recovery record exceeds its size limit."));
    }
    Ok(Some(record))
}
