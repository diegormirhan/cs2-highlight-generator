use crate::config::Res;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// Keep only small derived results, never file contents. Scans run outside the
// lock, and a file being downloaded or replaced must not poison later reads.
#[derive(PartialEq)]
pub(crate) struct Stamp(PathBuf, u64, std::time::SystemTime, Option<std::time::SystemTime>);
pub type FileCache<T> = Mutex<Vec<(Stamp, String, T)>>;

pub fn cached<T: Clone>(cache: &FileCache<T>, limit: usize, path: &Path, variant: &str, scan: impl FnOnce() -> Res<T>) -> Res<T> {
    let stamp = || {
        let m = path.metadata().ok()?;
        Some(Stamp(path.to_owned(), m.len(), m.modified().ok()?, m.created().ok()))
    };
    let Some(key) = stamp() else { return scan() };
    let lock = || cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, value)) = lock().iter().find(|(k, id, _)| k == &key && id == variant) {
        return Ok(value.clone());
    }
    let result = scan()?;
    if stamp().as_ref() == Some(&key) {
        let mut entries = lock();
        entries.retain(|(k, id, _)| k.0 != path || id != variant);
        if entries.len() >= limit { entries.remove(0); }
        entries.push((key, variant.to_owned(), result.clone()));
    }
    Ok(result)
}

#[test]
fn cache_separates_players_and_discards_changed_or_failed_scans() {
    let cache = Mutex::new(Vec::new());
    let f = tempfile::NamedTempFile::new().unwrap();
    let get = |id, n| cached(&cache, 16, f.path(), id, || Ok(n)).unwrap();
    assert_eq!((get("a", 1), get("a", 2), get("b", 3)), (1, 1, 3));
    f.as_file().set_len(10).unwrap();
    assert!(cached(&cache, 16, f.path(), "a", || Err("bad".into())).is_err());
    assert_eq!(get("a", 4), 4);
}
