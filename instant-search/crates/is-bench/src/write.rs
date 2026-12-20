//! Writes a planned dataset to disk: folders first, then files in parallel.
//! On Windows every file with a size is made sparse first, so the sizes are
//! real to every tool but take no disk space.

use std::fs::{self, File, FileTimes};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use crate::model::Dataset;

/// Creates the dataset under `root`, which must not exist or be an empty
/// folder: the writer never touches anything it did not create.
pub fn write(ds: &Dataset, root: &Path, threads: usize) -> io::Result<Duration> {
    if root.exists() {
        if fs::read_dir(root)?.next().is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} is not empty; refusing to write into it", root.display()),
            ));
        }
    } else {
        fs::create_dir_all(root)?;
    }
    let start = Instant::now();

    let mut dir_paths: Vec<PathBuf> = Vec::with_capacity(ds.dirs);
    for e in &ds.entries[..ds.dirs] {
        let parent = e.parent.map_or(root, |p| dir_paths[p as usize].as_path());
        let path = parent.join(&e.name);
        fs::create_dir(&path)?;
        dir_paths.push(path);
    }

    let files = &ds.entries[ds.dirs..];
    let done = AtomicUsize::new(0);
    let step = (files.len() / 10).max(1);
    let chunk = files.len().div_ceil(threads.max(1)).max(1);
    std::thread::scope(|s| -> io::Result<()> {
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                let dir_paths = &dir_paths;
                let done = &done;
                s.spawn(move || -> io::Result<()> {
                    for e in part {
                        let dir = e.parent.expect("files always have a folder") as usize;
                        let path = dir_paths[dir].join(&e.name);
                        let file = File::options().write(true).create_new(true).open(&path)?;
                        if e.size > 0 {
                            #[cfg(windows)]
                            is_winfs::set_sparse(&file)?;
                            file.set_len(e.size)?;
                        }
                        // Last, since setting the length updates the time.
                        let mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(e.mtime as u64);
                        file.set_times(FileTimes::new().set_modified(mtime))?;
                        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                        if n.is_multiple_of(step) {
                            eprintln!("  {n} / {} files", files.len());
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        for w in workers {
            w.join().expect("writer thread panicked")?;
        }
        Ok(())
    })?;
    Ok(start.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("isbench-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn writes_exactly_the_plan() {
        let ds = Dataset::plan(2_000, 9);
        let root = scratch("plan");
        write(&ds, &root, 4).unwrap();
        for (i, e) in ds.entries.iter().enumerate() {
            let path = root.join(ds.path(i));
            let meta = fs::metadata(&path).unwrap_or_else(|err| panic!("{path:?}: {err}"));
            assert_eq!(meta.is_dir(), e.is_dir, "{path:?}");
            if !e.is_dir {
                assert_eq!(meta.len(), e.size, "{path:?}");
                let mtime = meta
                    .modified()
                    .unwrap()
                    .duration_since(SystemTime::UNIX_EPOCH);
                assert_eq!(mtime.unwrap().as_secs() as i64, e.mtime, "{path:?}");
            }
        }
        let on_disk = walk_count(&root);
        assert_eq!(
            on_disk,
            ds.entries.len(),
            "extra or missing entries on disk"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_a_non_empty_folder() {
        let root = scratch("nonempty");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("keep.txt"), "user data").unwrap();
        let err = write(&Dataset::plan(10, 1), &root, 1).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(root.join("keep.txt")).unwrap(),
            "user data"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    fn walk_count(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                1 + if e.file_type().unwrap().is_dir() {
                    walk_count(&e.path())
                } else {
                    0
                }
            })
            .sum()
    }
}
