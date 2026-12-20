//! One local DP-2 profile. No samples, validation scores or device IDs.
use crate::{alignment::Guides, fit::Correction};
use rustix::fs::{self, AtFlags, FlockOperation, Mode, OFlags, RenameFlags};
use std::{
    env,
    fs::{DirBuilder, File},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::PathBuf,
};

const SETUP: &str = "ET5-v1 DP-2 2560x1440 597x336mm gap10mm tilt0";
const FILE: &str = "profile-v1";
const MAX_BYTES: u64 = 512;
const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);

#[derive(Clone, Copy)]
pub struct Profile {
    pub guides: Guides,
    pub correction: Correction,
}

impl Profile {
    fn encode(self) -> String {
        let [l, r] = self.guides.pixels();
        let [x, y, a, b, c, d] = self.correction.coefficients();
        format!("{SETUP}\n{l} {r}\n{x:?} {y:?} {a:?} {b:?} {c:?} {d:?}\n")
    }

    fn decode(text: &str) -> Option<Self> {
        let mut fields = text.strip_prefix(SETUP)?.split_ascii_whitespace();
        let guides =
            Guides::from_pixels([fields.next()?.parse().ok()?, fields.next()?.parse().ok()?])?;
        let mut values = [0.; 6];
        for v in &mut values {
            *v = fields.next()?.parse().ok()?;
        }
        let correction = Correction::from_coefficients(values)?;
        let profile = Self { guides, correction };
        (profile.encode() == text).then_some(profile)
    }
}

pub struct Profiles {
    directory: PathBuf,
    pub saved: Option<Profile>,
}

fn config_root(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    xdg.filter(|p| p.is_absolute())
        .or_else(|| home.filter(|p| p.is_absolute()).map(|p| p.join(".config")))
}

fn private(file: File, directory: bool) -> io::Result<File> {
    let m = file.metadata()?;
    let valid = if directory {
        m.is_dir() && m.mode() & 0o7777 == 0o700
    } else {
        m.is_file() && m.nlink() == 1 && m.mode() & 0o7777 == 0o600
    };
    if !valid || m.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

fn read(dir: &File) -> io::Result<Option<Profile>> {
    let fd = match fs::openat(dir, FILE, READ, Mode::empty()) {
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        result => result?,
    };
    let file = private(fd.into(), false)?;
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text)?;
    Profile::decode(&text)
        .map(Some)
        .ok_or(io::ErrorKind::InvalidData.into())
}

impl Profiles {
    pub fn local() -> io::Result<Self> {
        let get = |key| env::var_os(key).map(PathBuf::from);
        let root =
            config_root(get("XDG_CONFIG_HOME"), get("HOME")).ok_or(io::ErrorKind::NotFound)?;
        Self::open(root.join("et5-companion"))
    }

    pub fn open(directory: PathBuf) -> io::Result<Self> {
        let mut store = Self {
            directory,
            saved: None,
        };
        match store.dir() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            result => store.saved = read(&result?)?,
        }
        Ok(store)
    }

    fn dir(&self) -> io::Result<File> {
        let fd = fs::open(&self.directory, READ | OFlags::DIRECTORY, Mode::empty())?;
        private(fd.into(), true)
    }

    pub fn save(&mut self, profile: Profile) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.directory)?;
        let dir = self.dir()?;
        // Serialize concurrent companion saves and reject stale update confirmations.
        fs::flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
        if read(&dir)?.map(Profile::encode) != self.saved.map(Profile::encode) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let temp = format!(".saving-{}", std::process::id());
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let fd = fs::openat(&dir, &temp, flags, Mode::RUSR | Mode::WUSR)?;
        let result = (|| -> io::Result<()> {
            let mut file = private(fd.into(), false)?;
            file.write_all(profile.encode().as_bytes())?;
            file.sync_all()?;
            if self.saved.is_some() {
                fs::renameat(&dir, &temp, &dir, FILE)?;
            } else {
                fs::renameat_with(&dir, &temp, &dir, FILE, RenameFlags::NOREPLACE)?;
            }
            Ok(())
        })();
        if result.is_err() && fs::unlinkat(&dir, &temp, AtFlags::empty()).is_err() {
            eprintln!("Could not remove private staging file {temp} in the profile directory.");
        }
        result?;
        self.saved = Some(profile);
        dir.sync_all()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::{
        fs as disk,
        os::unix::fs::{PermissionsExt, symlink},
        sync::atomic::{AtomicUsize, Ordering},
    };

    pub struct Temp(pub PathBuf);
    impl Temp {
        pub fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = env::temp_dir().join(format!(
                "et5-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            DirBuilder::new().mode(0o700).create(&path).unwrap();
            Self(path)
        }
        pub fn store(&self) -> Profiles {
            Profiles::open(self.0.join("et5-companion")).unwrap()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            disk::remove_dir_all(&self.0).unwrap();
        }
    }

    fn example() -> Profile {
        Profile {
            guides: Guides::from_pixels([978, 1740]).unwrap(),
            correction: Correction::from_coefficients([0.562, 0.47, 1., 1e-17, -0.01, 0.9])
                .unwrap(),
        }
    }

    #[test]
    fn only_absolute_configuration_paths() {
        let home = Some(PathBuf::from("/home/example"));
        assert_eq!(
            config_root(Some("/config".into()), home.clone()),
            Some("/config".into())
        );
        for xdg in [None, Some("".into()), Some("relative".into())] {
            assert_eq!(
                config_root(xdg, home.clone()),
                Some("/home/example/.config".into())
            );
        }
        assert!(config_root(None, Some(".".into())).is_none());
        assert!(config_root(None, None).is_none());
    }

    #[test]
    fn rejects_bad_guides_setup_and_unusable_corrections() {
        let text = example().encode();
        for bad in [
            text.replace("DP-2", "DP-1"),
            text.replace("597", "600"),
            text.replace("v1", "v2"),
            text.replace("978 1740", "1740 978"),
            text.replace("978 1740", "80 2480"),
            text.replace("978 1740", "80 360"),
            text.replace("978 1740", "-2147483648 2147483647"),
            text.replace("0.562", "NaN"),
            text.replace("0.47", "1.6"),
            text.replace("1e-17", "inf"),
            text.replace("-0.01", "NaN"),
            text.replace("1.0 1e-17 -0.01 0.9", "0.4 0.0 0.0 0.4"),
            text.replace("1.0", "-1.0"),
            text.replace("0.9", "2.6"),
            text.trim_end().to_owned(),
            format!("{text}extra"),
        ] {
            assert!(Profile::decode(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn explicit_private_save_and_update_reject_stale_writers() {
        let test = Temp::new();
        let mut a = test.store();
        let mut stale = test.store();
        assert!(!a.directory.exists());
        a.save(example()).unwrap();
        let file = a.directory.join(FILE);
        assert_eq!(disk::metadata(&a.directory).unwrap().mode() & 0o777, 0o700);
        assert_eq!(disk::metadata(&file).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            disk::read_to_string(&file).unwrap(),
            "ET5-v1 DP-2 2560x1440 597x336mm gap10mm tilt0\n978 1740\n0.562 0.47 1.0 1e-17 -0.01 0.9\n"
        );
        assert!(stale.save(example()).is_err());
        let mut b = test.store();
        let other = Profile {
            guides: Guides::default(),
            ..example()
        };
        b.save(other).unwrap();
        assert!(a.save(example()).is_err());
        assert_eq!(test.store().saved.unwrap().encode(), other.encode());
        assert_eq!(disk::read_dir(&a.directory).unwrap().count(), 1);
    }

    #[test]
    fn unsafe_or_invalid_files_are_never_followed_or_replaced() {
        let test = Temp::new();
        let mut store = test.store();
        let dir = store.directory.clone();
        let file = dir.join(FILE);
        let check = |store: &mut Profiles| {
            assert!(Profiles::open(dir.clone()).is_err());
            assert!(store.save(example()).is_err());
        };
        symlink(&test.0, &dir).unwrap();
        check(&mut store);
        disk::remove_file(&dir).unwrap();
        store.save(example()).unwrap();
        for path in [&dir, &file] {
            let mode = disk::metadata(path).unwrap().permissions();
            disk::set_permissions(path, disk::Permissions::from_mode(mode.mode() | 0o004)).unwrap();
            check(&mut store);
            disk::set_permissions(path, mode).unwrap();
        }
        let backup = test.0.join("backup");
        disk::rename(&file, &backup).unwrap();
        symlink(&backup, &file).unwrap();
        check(&mut store);
        disk::remove_file(&file).unwrap();
        disk::hard_link(&backup, &file).unwrap();
        check(&mut store);
        disk::remove_file(&file).unwrap();
        disk::create_dir(&file).unwrap();
        check(&mut store);
        disk::remove_dir(&file).unwrap();
        disk::write(&file, "x".repeat(1024)).unwrap();
        disk::set_permissions(&file, disk::Permissions::from_mode(0o600)).unwrap();
        check(&mut store);
        assert_eq!(disk::metadata(&file).unwrap().len(), 1024);
        disk::write(&file, "partial").unwrap();
        check(&mut store);
        assert_eq!(disk::read_to_string(&file).unwrap(), "partial");
        assert_eq!(disk::read_to_string(backup).unwrap(), example().encode());
    }
}
