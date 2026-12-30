use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use disk::ext2::{Error, LastUse, Time, Volume};
use disk::{Disk, SECTOR};
use testkit::Rng;

const NOW: Time = Time { seconds: 1_766_000_000, ns: 999_999_999 };
const DIRECTORIES: [&str; 6] = ["", "a/", "a/b/", "a/b/c/", "d/", "d/e/"];
const FILES: u32 = 120;
const STEPS: usize = 1500;
const STEPS_PER_CHECK: usize = 250;

const WITHOUT_EXTRAS: &str = "^resize_inode,^dir_index,^ext_attr,^has_journal";
const WITH_EXTENTS: &str = "extent,^resize_inode,^dir_index,^has_journal,^64bit,^metadata_csum";
const VOLUMES: [(&str, &str, &str, u32); 7] = [
    ("1024", "128", WITHOUT_EXTRAS, 3 << 10),
    ("1024", "256", "ext_attr,^resize_inode,^dir_index", 8 << 10),
    ("2048", "256", WITH_EXTENTS, 8 << 10),
    ("4096", "256", WITH_EXTENTS, 24 << 10),
    ("4096", "256", "sparse_super,large_file,filetype,resize_inode,^dir_index", 40 << 10),
    ("1024", "128", "^filetype,dir_index", 8 << 10),
    ("4096", "256", "extent,flex_bg,64bit,huge_file,dir_nlink,extra_isize,dir_index,^metadata_csum", 40 << 10),
];

struct Memory(RefCell<Vec<u8>>);

impl Memory {
    fn range(first: u64, len: usize) -> std::ops::Range<usize> {
        let start = first as usize * SECTOR;
        start..start + len
    }
}

impl Disk for Memory {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        out.copy_from_slice(self.0.borrow().get(Self::range(first, out.len()))?);
        Some(())
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        self.0.borrow_mut().get_mut(Self::range(first, data.len()))?.copy_from_slice(data);
        Some(())
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("ext2-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn run(program: &str, arguments: &[&str]) -> (bool, Vec<u8>) {
    let output = Command::new(program).args(arguments).output().unwrap_or_else(|error| panic!("{program}: {error}"));
    (output.status.success(), output.stdout)
}

fn format(image: &Path, (block_size, inode_size, features, kib): (&str, &str, &str, u32), more: &[&str]) -> Memory {
    let size = format!("{kib}k");
    let mut arguments = vec!["-F", "-q", "-b", block_size, "-I", inode_size, "-N", "1024", "-O", features];
    arguments.extend(more);
    arguments.extend([image.to_str().unwrap(), &size]);
    assert!(run("mke2fs", &arguments).0, "mke2fs {arguments:?}");
    Memory(RefCell::new(fs::read(image).unwrap()))
}

fn check(image: &Path, memory: &Memory, when: &str) {
    fs::write(image, &*memory.0.borrow()).unwrap();
    let (is_clean, report) = run("e2fsck", &["-fn", image.to_str().unwrap()]);
    assert!(is_clean, "{when}: {}", String::from_utf8_lossy(&report));
}

fn debugfs(image: &Path, request: &str) -> Vec<u8> {
    run("debugfs", &["-R", request, image.to_str().unwrap()]).1
}

#[derive(Default)]
struct File {
    data: Vec<u8>,
    attributes: BTreeMap<String, Vec<u8>>,
}

#[derive(Default)]
struct Model {
    files: BTreeMap<String, Rc<RefCell<File>>>,
    directories: BTreeSet<String>,
}

impl Model {
    fn parent_of(path: &str) -> &str {
        path.rsplit_once('/').map_or("", |(parent, _)| parent)
    }

    fn holds(&self, path: &str) -> bool {
        self.files.contains_key(path) || self.directories.contains(path)
    }

    fn can_hold(&self, path: &str) -> bool {
        self.directories.contains(Self::parent_of(path))
    }

    fn is_free(&self, path: &str) -> bool {
        self.can_hold(path) && !self.holds(path)
    }

    fn is_empty(&self, directory: &str) -> bool {
        let all = self.files.keys().chain(&self.directories);
        !all.filter(|path| !path.is_empty()).any(|path| Self::parent_of(path) == directory)
    }
}

struct Trial<'a> {
    volume: &'a Volume<&'a Memory>,
    model: Model,
    rng: Rng,
    has_attributes: bool,
}

fn new_data(rng: &mut Rng, most: u32) -> Vec<u8> {
    let first = rng.byte();
    (0..rng.below(most)).map(|index| first.wrapping_add((index * 31 + (index >> 8)) as u8)).collect()
}

impl Trial<'_> {
    fn path(&mut self) -> String {
        let directory = DIRECTORIES[self.rng.below(6)];
        let number = self.rng.below(FILES);
        let filler = &"-longer-names-fill-a-directory-sooner"[..number % 38];
        format!("{directory}file-{number}{filler}")
    }

    fn directory(&mut self) -> String {
        DIRECTORIES[1 + self.rng.below(5)].trim_end_matches('/').to_owned()
    }

    fn contents(&self, path: &str) -> Vec<u8> {
        let file = self.volume.find(path.as_bytes()).unwrap();
        let mut data = vec![0; file.inode.size() as usize];
        assert_eq!(self.volume.read_file(&file, 0, &mut data), Ok(data.len()));
        data
    }

    fn expect(result: Result<(), Error>, is_possible: bool, what: &str) -> bool {
        assert!(result != Err(Error::Full) || is_possible, "{what}: full, but not possible anyway");
        assert!(result == Err(Error::Full) || result.is_ok() == is_possible, "{what}: {result:?}");
        result.is_ok()
    }

    fn write(&mut self, path: &str) {
        let most = if self.rng.below(10) == 0 { 400_000 } else { 20_000 };
        let data = new_data(&mut self.rng, most);
        let result = self.volume.write_file(path.as_bytes(), &data, NOW);
        let is_written = Self::expect(result, self.model.can_hold(path), path);
        match self.model.files.get(path) {
            Some(file) => file.borrow_mut().data = if is_written { data } else { Vec::new() },
            None if is_written => {
                self.model.files.insert(path.to_owned(), Rc::new(RefCell::new(File { data, ..File::default() })));
            }
            None => {}
        }
    }

    fn write_at(&mut self, path: &str) {
        let data = new_data(&mut self.rng, 30_000);
        let most = [2000, 60_000, 900_000][self.rng.below(3)];
        let offset = self.rng.below(most);
        let result = self.volume.write_at(path.as_bytes(), offset as u64, &data, NOW);
        let is_possible = self.model.can_hold(path) || data.is_empty();
        let is_written = Self::expect(result, is_possible, path) && !data.is_empty();
        if is_written {
            let mut file = self.model.files.entry(path.to_owned()).or_default().borrow_mut();
            let end = file.data.len().max(offset + data.len());
            file.data.resize(end, 0);
            file.data[offset..offset + data.len()].copy_from_slice(&data);
        } else if let Some(file) = self.model.files.get(path) {
            let left = self.contents(path);
            assert_eq!(left.len(), file.borrow().data.len());
            file.borrow_mut().data = left;
        }
    }

    fn rename(&mut self, path: &str, other: &str) {
        let (files, volume) = (&self.model.files, self.volume);
        let is_possible = files.contains_key(path) && self.model.can_hold(other);
        if self.rng.below(4) == 0 {
            let is_possible = is_possible && files.contains_key(other);
            if Self::expect(volume.exchange(path.as_bytes(), other.as_bytes(), NOW), is_possible, path) {
                let [first, second] = [path, other].map(|path| files[path].clone());
                self.model.files.extend([(path.to_owned(), second), (other.to_owned(), first)]);
            }
            return;
        }
        let is_same = is_possible && files.get(other).is_some_and(|file| Rc::ptr_eq(file, &files[path]));
        if Self::expect(volume.rename(path.as_bytes(), other.as_bytes(), true, NOW), is_possible, path) && !is_same {
            let file = self.model.files.remove(path).unwrap();
            self.model.files.insert(other.to_owned(), file);
        }
    }

    fn move_directory(&mut self, path: &str, other: &str) {
        let is_inside = other.starts_with(path) && other.as_bytes().get(path.len()).is_none_or(|&byte| byte == b'/');
        let is_there = self.model.directories.contains(path);
        let takes_place = self.model.directories.contains(other) && self.model.is_empty(other);
        let has_place = self.model.is_free(other) || self.model.can_hold(other) && takes_place;
        let is_possible = is_there && (path == other || has_place && !is_inside);
        if !Self::expect(self.volume.rename(path.as_bytes(), other.as_bytes(), true, NOW), is_possible, path) {
            return;
        }
        let moved = |name: &String| match name.strip_prefix(path) {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{other}{rest}"),
            _ => name.clone(),
        };
        self.model.directories = self.model.directories.iter().map(moved).collect();
        self.model.files = self.model.files.iter().map(|(name, file)| (moved(name), file.clone())).collect();
    }

    fn resize(&mut self, path: &str) {
        let file = self.model.files.get(path);
        let size = self.rng.below(60_000);
        if Self::expect(self.volume.resize(path.as_bytes(), size as u64, NOW), file.is_some(), path) {
            file.unwrap().borrow_mut().data.resize(size, 0);
        }
    }

    fn punch(&mut self, path: &str, block_size: usize) {
        let unit = if self.rng.below(2) == 0 { 1 } else { block_size };
        let (first, count) = (self.rng.below(20_000) / unit * unit, 1 + self.rng.below(20_000) / unit * unit);
        let file = self.model.files.get(path);
        match self.volume.punch(path.as_bytes(), first as u64, count as u64) {
            Ok(_) => {
                let data = &mut file.unwrap().borrow_mut().data;
                let end = data.len();
                data[first.min(end)..(first + count).min(end)].fill(0);
            }
            Err(error) => assert!(file.is_none() || error == Error::TooLarge, "{path}: {error:?}"),
        }
    }

    fn set_attribute(&mut self, path: &str) {
        let name = format!("user.attribute{}", self.rng.below(5));
        let file = self.model.files.get(path);
        if self.rng.below(3) == 0 {
            let is_possible = file.is_some_and(|file| file.borrow().attributes.contains_key(&name));
            if Self::expect(self.volume.remove_attribute(path.as_bytes(), name.as_bytes()), is_possible, path) {
                file.unwrap().borrow_mut().attributes.remove(&name);
            }
            return;
        }
        let value = new_data(&mut self.rng, 180);
        if Self::expect(self.volume.set_attribute(path.as_bytes(), name.as_bytes(), &value), file.is_some(), path) {
            file.unwrap().borrow_mut().attributes.insert(name, value);
        }
    }

    fn change(&mut self, block_size: usize) {
        let (path, other) = (self.path(), self.path());
        match self.rng.below(24) {
            0..6 => self.write(&path),
            6..10 => self.write_at(&path),
            10..12 => {
                let is_there = self.model.files.contains_key(&path);
                if Self::expect(self.volume.remove(path.as_bytes(), NOW), is_there, &path) {
                    self.model.files.remove(&path);
                }
            }
            12..15 => {
                let path = self.directory();
                let result = self.volume.make_directory(path.as_bytes(), NOW);
                if Self::expect(result, self.model.is_free(&path), &path) {
                    self.model.directories.insert(path);
                }
            }
            15 => {
                let path = self.directory();
                let is_possible = self.model.directories.contains(&path) && self.model.is_empty(&path);
                if Self::expect(self.volume.remove(path.as_bytes(), NOW), is_possible, &path) {
                    self.model.directories.remove(&path);
                }
            }
            16 => {
                let (path, other) = (self.directory(), self.directory());
                self.move_directory(&path, &other);
            }
            17 | 18 => self.rename(&path, &other),
            19 => {
                let file = self.model.files.get(&path).cloned();
                let is_possible = file.is_some() && self.model.is_free(&other);
                if Self::expect(self.volume.link(path.as_bytes(), other.as_bytes(), NOW), is_possible, &path) {
                    self.model.files.insert(other, file.unwrap());
                }
            }
            20 => self.resize(&path),
            21 => self.punch(&path, block_size),
            _ if self.has_attributes => self.set_attribute(&path),
            _ => {}
        }
    }

    fn compare(&self) {
        for (path, file) in &self.model.files {
            let file = file.borrow();
            assert!(self.contents(path) == file.data, "{path} does not hold what was written");
            let node = self.volume.find(path.as_bytes()).unwrap();
            for (name, value) in &file.attributes {
                assert_eq!(self.volume.attribute(&node, name.as_bytes(), <[u8]>::to_vec).as_ref(), Ok(value), "{path}");
            }
        }
        for path in &self.model.directories {
            let mut listed = BTreeSet::new();
            let directory = self.volume.find(path.as_bytes()).unwrap();
            let add = |name: &[u8]| listed.insert(String::from_utf8(name.to_vec()).unwrap());
            let mut add = add;
            self.volume.list(&directory, |name, _| add(name)).unwrap();
            listed.remove("lost+found");
            let all = self.model.files.keys().chain(&self.model.directories);
            let inside = all.filter(|other| !other.is_empty() && Model::parent_of(other) == path);
            let expected: BTreeSet<_> = inside.map(|other| other.rsplit('/').next().unwrap().to_owned()).collect();
            assert_eq!(listed, expected, "{path:?}");
        }
    }
}

#[test]
#[ignore = "needs mke2fs, e2fsck and debugfs"]
fn random_changes_leave_clean_volumes() {
    let folder = Folder::new("changes");
    let image = folder.file("image");
    for (round, volume) in VOLUMES.into_iter().enumerate() {
        let memory = format(&image, volume, &[]);
        let block_size = volume.0.parse().unwrap();
        let mut model = Model::default();
        model.directories.insert(String::new());
        let opened = Volume::open(&memory, 0).unwrap();
        let has_attributes = volume.1 == "256";
        let mut trial = Trial { volume: &opened, model, rng: Rng::new(round as u64), has_attributes };
        for step in 1..=STEPS {
            trial.change(block_size);
            if step % STEPS_PER_CHECK == 0 {
                check(&image, &memory, &format!("{volume:?} after {step} changes"));
                trial.compare();
            }
        }
        for (path, file) in trial.model.files.iter().take(8) {
            let file = file.borrow();
            assert!(debugfs(&image, &format!("cat /{path}")) == file.data, "debugfs reads something else in {path}");
            for (name, value) in file.attributes.iter().filter(|(_, value)| !value.is_empty()) {
                let shown = debugfs(&image, &format!("ea_get -V /{path} {name}"));
                assert!(shown.windows(value.len()).any(|part| part == value), "debugfs reads another {name} of {path}");
            }
        }
    }
}

#[test]
#[ignore = "needs mke2fs"]
fn files_that_mke2fs_wrote_can_be_read() {
    let folder = Folder::new("reading");
    let source = folder.file("source");
    fs::create_dir_all(source.join("sub")).unwrap();
    let mut rng = Rng::new(9);
    let files: Vec<_> = [0, 1, 1023, 4096, 70_000, 700_000, 5_000_000]
        .into_iter()
        .map(|size| (format!("sub/file-{size}"), (0..size).map(|_| rng.byte()).collect::<Vec<_>>()))
        .collect();
    files.iter().for_each(|(name, data)| fs::write(source.join(name), data).unwrap());
    std::os::unix::fs::symlink("sub/file-70000", source.join("link")).unwrap();
    let long_target = format!("{}sub/file-70000", "./".repeat(300));
    std::os::unix::fs::symlink(&long_target, source.join("long-link")).unwrap();
    for (block_size, inode_size, features, _) in VOLUMES {
        let volume = (block_size, inode_size, features, 20 << 10);
        let memory = format(&folder.file("image"), volume, &["-d", source.to_str().unwrap()]);
        let opened = Volume::open(&memory, 0).unwrap();
        for (name, target) in [("link", "sub/file-70000"), ("long-link", &long_target)] {
            let link = opened.find_link(name.as_bytes()).unwrap();
            assert_eq!(opened.target(&link.inode).unwrap(), target.as_bytes());
        }
        for (name, data) in &files {
            let node = opened.find(name.as_bytes()).unwrap();
            let mut read = vec![0; data.len()];
            assert_eq!(opened.read_file(&node, 0, &mut read), Ok(data.len()));
            assert!(read == *data, "{volume:?} {name}");
        }
    }
}

#[test]
#[ignore = "needs mke2fs, e2fsck and debugfs"]
fn a_device_has_a_number_and_no_blocks() {
    let folder = Folder::new("devices");
    let image = folder.file("image");
    format(&image, ("4096", "256", WITH_EXTENTS, 4 << 10), &[]);
    run("debugfs", &["-w", "-R", "mknod old c 1 3", image.to_str().unwrap()]);
    let memory = Memory(RefCell::new(fs::read(&image).unwrap()));
    let volume = Volume::open(&memory, 0).unwrap();
    let number = |path: &str| volume.find(path.as_bytes()).unwrap().inode.major_and_minor();
    assert_eq!(number("old"), Some([1, 3]));
    let free = volume.space().unwrap().free_blocks;
    for (path, is_disk, numbers) in [("new", false, [5, 1]), ("disk", true, [259, 70_000]), ("gone", true, [8, 17])] {
        volume.make_device(path.as_bytes(), is_disk, numbers, NOW).unwrap();
        assert_eq!(number(path), Some(numbers));
        assert_eq!(volume.write_file(path.as_bytes(), b"text", NOW), Err(Error::Unsupported));
        assert_eq!(volume.resize(path.as_bytes(), 9, NOW), Err(Error::Unsupported));
    }
    volume.remove(b"old", NOW).unwrap();
    volume.remove(b"gone", NOW).unwrap();
    assert_eq!(volume.space().unwrap().free_blocks, free);
    check(&image, &memory, "devices");
    let [new, disk] = ["stat new", "stat disk"].map(|command| debugfs(&image, command));
    assert!(String::from_utf8_lossy(&new).contains("Device major/minor number: 05:01"));
    assert!(String::from_utf8_lossy(&disk).contains("(New-style) Device major/minor number: 259:70000"));
}

#[test]
#[ignore = "needs mke2fs and e2fsck"]
fn an_indexed_directory_can_change() {
    let folder = Folder::new("index");
    let (source, image) = (folder.file("source"), folder.file("image"));
    fs::create_dir_all(&source).unwrap();
    (0..400).for_each(|number| fs::write(source.join(format!("file-{number}")), []).unwrap());
    format(&image, ("1024", "128", "dir_index", 8 << 10), &["-d", source.to_str().unwrap()]);
    run("e2fsck", &["-fyD", image.to_str().unwrap()]);
    assert!(String::from_utf8_lossy(&debugfs(&image, "stat /")).contains("Flags: 0x1000"));
    let memory = Memory(RefCell::new(fs::read(&image).unwrap()));
    let volume = Volume::open(&memory, 0).unwrap();
    for number in 0..100 {
        volume.write_file(format!("new-{number}").as_bytes(), b"new", NOW).unwrap();
        volume.remove(format!("file-{}", number * 3).as_bytes(), NOW).unwrap();
    }
    check(&image, &memory, "a changed index");
}

#[test]
#[ignore = "needs mke2fs, e2fsck and debugfs"]
fn a_socket_has_a_name() {
    let folder = Folder::new("socket");
    let image = folder.file("image");
    let memory = format(&image, VOLUMES[2], &[]);
    let volume = Volume::open(&memory, 0).unwrap();
    volume.make_socket(b"server", NOW).unwrap();
    assert_eq!(volume.make_socket(b"server", NOW), Err(Error::Exists));
    volume.link(b"server", b"other", NOW).unwrap();
    volume.remove(b"server", NOW).unwrap();
    check(&image, &memory, "a socket");
    assert!(String::from_utf8_lossy(&debugfs(&image, "stat /other")).contains("Type: socket"));
}

#[test]
#[ignore = "needs mke2fs"]
fn a_volume_with_checksums_can_only_be_read() {
    let folder = Folder::new("checksums");
    let source = folder.file("source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("file"), b"content").unwrap();
    let volume = ("4096", "256", "extent,has_journal,64bit,metadata_csum", 40 << 10);
    let memory = format(&folder.file("image"), volume, &["-d", source.to_str().unwrap()]);
    let before = memory.0.borrow().clone();
    let opened = Volume::open(&memory, 0).unwrap();
    let mut read = [0; 9];
    assert_eq!(opened.read_file(&opened.find(b"file").unwrap(), 0, &mut read), Ok(7));
    assert_eq!(&read[..7], b"content");
    assert_eq!(opened.write_file(b"file", b"other", NOW), Err(Error::Unsupported));
    assert_eq!(opened.make_directory(b"directory", NOW), Err(Error::Unsupported));
    assert_eq!(opened.remove(b"file", NOW), Err(Error::Unsupported));
    assert!(*memory.0.borrow() == before);
}

#[test]
#[ignore = "needs mke2fs and e2fsck"]
fn a_volume_that_was_cut_short_stays_marked_until_it_was_checked() {
    use LastUse::{CutShort, Proper};
    let folder = Folder::new("state");
    let file = folder.file("volume");
    format(&file, ("4096", "256", WITH_EXTENTS, 4 << 10), &[]);
    let use_once = |has_end: bool| {
        let memory = Memory(RefCell::new(fs::read(&file).unwrap()));
        let volume = Volume::open(&memory, 0).unwrap();
        let last = volume.start_use().unwrap();
        if has_end && last == Proper {
            volume.end_use().unwrap();
        }
        fs::write(&file, &*memory.0.borrow()).unwrap();
        last
    };
    assert_eq!([true, false, true, true].map(use_once), [Proper, Proper, CutShort, CutShort]);
    run("e2fsck", &["-p", file.to_str().unwrap()]);
    assert_eq!([true, true].map(use_once), [Proper; 2]);
}

#[test]
#[ignore = "needs mke2fs and debugfs"]
fn a_volume_as_linux_makes_it_can_be_read() {
    let folder = Folder::new("ext4");
    let (file, content) = (folder.file("volume"), folder.file("content"));
    let (path, content) = (file.to_str().unwrap(), content.to_str().unwrap());
    let data: Vec<u8> = (0..300_000u32).map(|index| ((index * 7) >> 3) as u8).collect();
    fs::write(content, &data).unwrap();
    assert!(run("mke2fs", &["-q", "-F", "-t", "ext4", path, "64M"]).0);
    assert!(run("debugfs", &["-w", "-R", &format!("write {content} file"), path]).0);
    let memory = Memory(RefCell::new(fs::read(&file).unwrap()));
    let volume = Volume::open(&memory, 0).unwrap();
    let mut found = vec![0; data.len() + 1];
    let node = volume.find(b"file").unwrap();
    assert_eq!((volume.read_file(&node, 0, &mut found).unwrap(), &found[..data.len()]), (data.len(), &data[..]));
    if !volume.can_change() {
        assert!(volume.write_file(b"other", b"text", NOW).is_err());
        assert!(*memory.0.borrow() == fs::read(&file).unwrap(), "nothing was changed");
    }
}
