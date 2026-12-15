//! Where the database lives and how it arrives: the user's cache, a
//! system copy when lensfun is installed, and a download of the
//! database's own tarball on first use.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::db::Database;

/// The database's version, which is the tarball's name and the
/// directory the files keep.
pub const VERSION: u32 = 2;

/// Where the tarball is published, in the order tried: the database's
/// own site, and its maintainer's mirror.
pub const SOURCES: &[&str] = &[
    "https://lensfun.github.io/db/",
    "https://wilson.bronger.org/lensfun-db/",
];

/// The database's own site, to read about it.
pub const HOME: &str = "https://lensfun.github.io";

/// The database's license.
pub const LICENSE: (&str, &str) = (
    "CC BY-SA 3.0",
    "https://creativecommons.org/licenses/by-sa/3.0/",
);

/// About how large the tarball is, for a sheet to say.
pub const APPROX_BYTES: u64 = 450_000;

/// Download progress.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub done: u64,
    /// Zero when the server did not say.
    pub total: u64,
}

/// The database's places on this machine.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// The user's cache: `$XDG_CACHE_HOME/greycard/lensfun` when that
    /// is set, else `greycard/lensfun` under the platform's cache
    /// directory: `~/.cache` on Linux, `~/Library/Caches` on macOS,
    /// `%LOCALAPPDATA%` on Windows.
    pub fn user() -> Result<Self, Error> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(dirs::cache_dir)
            .ok_or(Error::NoCacheDir)?;
        Ok(Self::at(base.join("greycard").join("lensfun")))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory the fetched files keep.
    pub fn dir(&self) -> PathBuf {
        self.root.join(format!("version_{VERSION}"))
    }

    /// The directories a database may be read from, in the order
    /// tried: the fetched copy, then lensfun's own places on a system
    /// that has it.
    pub fn candidates(&self) -> Vec<PathBuf> {
        let mut out = vec![self.dir()];
        for sys in [
            "/var/lib/lensfun-updates",
            "/usr/share/lensfun",
            "/usr/local/share/lensfun",
        ] {
            out.push(Path::new(sys).join(format!("version_{VERSION}")));
        }
        out
    }

    /// Whether a fetched copy is here.
    pub fn have(&self) -> bool {
        self.dir().join("timestamp.txt").is_file()
    }

    /// The first database that reads, and where it came from.
    pub fn load(&self) -> Option<(Database, PathBuf)> {
        let found = self
            .candidates()
            .into_iter()
            .find_map(|dir| match Database::load_dir(&dir) {
                Ok(db) => Some((db, dir)),
                Err(e) => {
                    log::debug!("no lens database in {}: {e}", dir.display());
                    None
                }
            });
        match &found {
            Some((db, dir)) => log::info!(
                "lens database {}: {} cameras, {} lenses",
                dir.display(),
                db.cameras.len(),
                db.lenses.len()
            ),
            // The callers say so in their own words: the editor's
            // panel offers the fetch, the CLI says to run with it.
            None => log::debug!("no lens database in any of the places tried"),
        }
        found
    }

    /// Fetch the tarball from the first source that answers and
    /// unpack its XML files into [`Store::dir`], with a note of the
    /// license beside them.
    pub fn fetch(&self, mut progress: impl FnMut(Progress)) -> Result<(), Error> {
        let name = format!("version_{VERSION}.tar.bz2");
        let mut last = None;
        for base in SOURCES {
            let url = format!("{base}{name}");
            match fetch_bytes(agent(), &url, &mut progress) {
                Ok(bytes) => {
                    log::info!("lens database fetched from {url}");
                    return self.unpack(&bytes, &url);
                }
                Err(e) => {
                    log::warn!("lens database from {url}: {e}");
                    last = Some(e);
                }
            }
        }
        Err(last.unwrap_or(Error::NoSource))
    }

    fn unpack(&self, bytes: &[u8], url: &str) -> Result<(), Error> {
        let dir = self.dir();
        let part = self.root.join(format!("version_{VERSION}.part"));
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part)?;
        let decoder = bzip2::read::MultiBzDecoder::new(bytes);
        let mut archive = tar::Archive::new(decoder);
        let mut files = 0;
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry.path()?.into_owned();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.ends_with(".xml") || !entry.header().entry_type().is_file() {
                continue;
            }
            // The entry is read to a limit: the tarball's cap bounds
            // what is downloaded, not what a bomb of compressed bytes
            // unpacks to. Only the name is joined, so a `..` in an
            // entry's path cannot leave `part`.
            let mut text = Vec::new();
            let read = (&mut entry).take(MAX_XML_ENTRY).read_to_end(&mut text)?;
            if read as u64 >= MAX_XML_ENTRY {
                log::warn!("{name}: larger than the most an entry is read as, skipped");
                continue;
            }
            if files >= MAX_XML_FILES {
                let _ = std::fs::remove_dir_all(&part);
                return Err(Error::Xml(format!(
                    "the tarball holds more than {MAX_XML_FILES} files"
                )));
            }
            std::fs::write(part.join(name), text)?;
            files += 1;
        }
        if files == 0 {
            let _ = std::fs::remove_dir_all(&part);
            return Err(Error::Empty(part));
        }
        std::fs::write(
            part.join("timestamp.txt"),
            format!(
                "{}\n",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
            ),
        )?;
        std::fs::write(part.join("LICENSE.txt"), license_note(url))?;
        // The old database is moved aside, not removed: a rename that
        // fails leaves it to put back, so a failed fetch costs the
        // database nothing.
        let backup = self.root.join(format!("version_{VERSION}.old"));
        let _ = std::fs::remove_dir_all(&backup);
        if dir.exists() {
            std::fs::rename(&dir, &backup)?;
        }
        replace_dir(&part, &dir, &backup, |from, to| std::fs::rename(from, to))
    }
}

/// Move `part` to `dir`, the old `dir` already moved to `backup`, and
/// put the backup back when the move fails. `rename` is the move, so
/// a test can fail it.
fn replace_dir(
    part: &Path,
    dir: &Path,
    backup: &Path,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), Error> {
    match rename(part, dir) {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(backup);
            Ok(())
        }
        Err(e) => {
            if backup.exists() {
                let _ = rename(backup, dir);
            }
            Err(e.into())
        }
    }
}

/// The note written beside the files.
pub fn license_note(url: &str) -> String {
    format!(
        "The lensfun lens database\n\nLicence: {} <{}>\nSource: {url}\nProject: https://lensfun.github.io/\n\nDownloaded by greycard on first use. greycard does not redistribute these files.\n",
        LICENSE.0, LICENSE.1
    )
}

/// The most the tarball is read as, whatever a server says: a
/// Content-Length is a claim, not a fact. The tarball is about 450
/// KiB; this leaves a hundredfold of room.
const MAX_TARBALL: u64 = 64 << 20;

/// The most one XML entry of the tarball is unpacked as, so a bomb of
/// compressed bytes cannot fill the memory. The database's largest
/// file is far under this.
const MAX_XML_ENTRY: u64 = 16 << 20;

/// The most XML files one tarball is unpacked as, so entries of any
/// size cannot add up to a full disk. The system's database has 55;
/// this leaves about eighteen times that.
const MAX_XML_FILES: usize = 1000;

/// The agent every fetch here goes through. ureq sets no timeout of
/// its own, so a connection that went silent would hang the fetch
/// forever; a stall is bounded per read instead, never as a whole,
/// since a slow line is fine as long as it moves. HTTPS only, as the
/// model store's fetches are: a redirect off https is refused, so a
/// machine in the middle cannot serve the tarball over plain HTTP.
fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::LazyLock<ureq::Agent> =
        std::sync::LazyLock::new(|| build_agent(true, std::time::Duration::from_secs(60)));
    &AGENT
}

/// An agent with the given stall limit; a test passes a short one and
/// plain HTTP, for a server on the loopback.
fn build_agent(https_only: bool, per_read: std::time::Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(https_only)
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .timeout_per_read(Some(per_read))
        .build()
        .into()
}

fn fetch_bytes(
    agent: &ureq::Agent,
    url: &str,
    progress: &mut impl FnMut(Progress),
) -> Result<Vec<u8>, Error> {
    let http = |e: String| Error::Http {
        url: url.to_string(),
        message: e,
    };
    let mut response = agent.get(url).call().map_err(|e| http(e.to_string()))?;
    let total = response.body().content_length().unwrap_or(0);
    let mut reader = response.body_mut().as_reader();
    let mut out = Vec::with_capacity(total.min(MAX_TARBALL) as usize);
    let mut buf = vec![0u8; 1 << 16];
    progress(Progress { done: 0, total });
    loop {
        let n = reader.read(&mut buf).map_err(|e| http(e.to_string()))?;
        if n == 0 {
            break;
        }
        if out.len() as u64 + n as u64 > MAX_TARBALL {
            return Err(http("the tarball came to more than the most read".into()));
        }
        out.extend_from_slice(&buf[..n]);
        progress(Progress {
            done: out.len() as u64,
            total,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_is_under_the_cache_and_a_tarball_unpacks() {
        let s = Store::user().expect("a cache directory in the test environment");
        assert!(s.root().ends_with("greycard/lensfun"));
        assert!(s.dir().ends_with("version_2"));
        assert_eq!(s.candidates().len(), 4);
        // A tarball made here: one XML file, one other, unpacked into
        // the versioned directory with its notes.
        let dir = std::env::temp_dir().join(format!("greycard-lens-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&dir);
        let store = Store::at(&dir);
        assert!(!store.have());
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let mut header = tar::Header::new_gnu();
            header.set_size(crate::db::SAMPLE.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            builder
                .append_data(
                    &mut header,
                    "version_2/sample.xml",
                    crate::db::SAMPLE.as_bytes(),
                )
                .unwrap();
            let mut header = tar::Header::new_gnu();
            header.set_size(3);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            builder
                .append_data(&mut header, "version_2/other.dtd", &b"abc"[..])
                .unwrap();
            builder.finish().unwrap();
        }
        let mut bz = Vec::new();
        {
            use std::io::Write;
            let mut enc = bzip2::write::BzEncoder::new(&mut bz, bzip2::Compression::fast());
            enc.write_all(&tar_bytes).unwrap();
            enc.finish().unwrap();
        }
        store.unpack(&bz, "test://tarball").unwrap();
        assert!(store.have());
        assert!(store.dir().join("sample.xml").is_file());
        assert!(!store.dir().join("other.dtd").exists());
        assert!(
            std::fs::read_to_string(store.dir().join("LICENSE.txt"))
                .unwrap()
                .contains("CC BY-SA 3.0")
        );
        let (db, from) = store.load().unwrap();
        assert_eq!(from, store.dir());
        assert_eq!(db.lenses.len(), 6);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A bzip2 tarball of the named regular files.
    fn tarball(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        use std::io::Write;
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            for (name, body) in files {
                let mut header = tar::Header::new_gnu();
                header.set_size(body.len() as u64);
                header.set_mode(0o644);
                header.set_entry_type(tar::EntryType::Regular);
                builder.append_data(&mut header, name, &body[..]).unwrap();
            }
            builder.finish().unwrap();
        }
        let mut bz = Vec::new();
        let mut enc = bzip2::write::BzEncoder::new(&mut bz, bzip2::Compression::fast());
        enc.write_all(&tar_bytes).unwrap();
        enc.finish().unwrap();
        bz
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-lens-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        dir
    }

    /// The real database's file count is far under the cap.
    #[test]
    fn the_file_cap_leaves_room_over_the_real_database() {
        let n = std::fs::read_dir("/usr/share/lensfun/version_1")
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "xml"))
                    .count()
            })
            .unwrap_or(0);
        assert!(n * 10 <= MAX_XML_FILES, "{n} files");
    }

    #[test]
    fn an_entry_of_the_most_is_skipped() {
        let dir = scratch("big");
        let store = Store::at(&dir);
        let big = vec![b' '; MAX_XML_ENTRY as usize];
        let bz = tarball(&[
            ("version_2/big.xml".into(), big),
            (
                "version_2/sample.xml".into(),
                crate::db::SAMPLE.as_bytes().to_vec(),
            ),
        ]);
        store.unpack(&bz, "test://tarball").unwrap();
        assert!(!store.dir().join("big.xml").exists());
        assert!(store.dir().join("sample.xml").is_file());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn more_files_than_the_cap_are_refused_and_leave_nothing() {
        let dir = scratch("many");
        let store = Store::at(&dir);
        let files: Vec<_> = (0..=MAX_XML_FILES)
            .map(|i| (format!("version_2/f{i}.xml"), b"<lensdatabase/>".to_vec()))
            .collect();
        let err = store
            .unpack(&tarball(&files), "test://tarball")
            .unwrap_err();
        assert!(matches!(err, Error::Xml(_)), "{err}");
        assert!(!store.have());
        assert!(!dir.join(format!("version_{VERSION}.part")).exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_failed_rename_restores_the_old_database() {
        let dir = scratch("restore");
        std::fs::create_dir_all(&dir).unwrap();
        let (part, live, backup) = (dir.join("p"), dir.join("d"), dir.join("b"));
        std::fs::create_dir_all(&part).unwrap();
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::write(backup.join("old.xml"), "old").unwrap();
        // The move of the new files fails; the move back is real.
        let err = replace_dir(&part, &live, &backup, |from, to| {
            if from == part {
                Err(std::io::Error::other("held open"))
            } else {
                std::fs::rename(from, to)
            }
        })
        .unwrap_err();
        assert!(matches!(err, Error::Io(_)), "{err}");
        assert_eq!(
            std::fs::read_to_string(live.join("old.xml")).unwrap(),
            "old"
        );
        assert!(!backup.exists());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A server that accepts and says nothing ends the fetch at the
    /// stall limit, not never.
    #[test]
    fn a_silent_server_ends_the_fetch_within_the_limit() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", listener.local_addr().unwrap());
        // The server holds the connection until the client closes it,
        // or twenty seconds; the test joins it, so nothing outlives it.
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(std::time::Duration::from_secs(20)))
                .unwrap();
            let mut buf = [0u8; 4096];
            while conn.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        let agent = build_agent(false, std::time::Duration::from_millis(300));
        let started = std::time::Instant::now();
        let result = fetch_bytes(&agent, &url, &mut |_| {});
        let took = started.elapsed();
        assert!(matches!(result, Err(Error::Http { .. })));
        assert!(took < std::time::Duration::from_secs(10), "{took:?}");
        server.join().unwrap();
    }
}
