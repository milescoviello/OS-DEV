use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Files {
    contents: BTreeMap<String, Vec<u8>>,
    directories: BTreeSet<String>,
    current: String,
}

pub enum Found {
    File(usize),
    Directory,
}

impl Files {
    pub fn new(contents: BTreeMap<String, Vec<u8>>) -> Self {
        let directories = BTreeSet::from([String::new(), "tmp".to_owned()]);
        let contents = contents.into_iter().map(|(path, bytes)| (path.trim_start_matches('/').to_owned(), bytes));
        let contents = contents.collect();
        Self { contents, directories, current: String::new() }
    }

    /// Without the first `/`, so that a program that only knows the root can leave it out.
    fn place(&self, path: &str) -> String {
        let start = if path.starts_with('/') { "" } else { &self.current };
        let mut parts = Vec::new();
        for part in start.split('/').chain(path.split('/')) {
            match part {
                "" | "." => {}
                ".." => _ = parts.pop(),
                _ => parts.push(part),
            }
        }
        parts.join("/")
    }

    fn has_parent(&self, place: &str) -> bool {
        self.directories.contains(place.rsplit_once('/').map_or("", |(parent, _)| parent))
    }

    pub fn read(&self, path: &str) -> Option<&Vec<u8>> {
        self.contents.get(&self.place(path))
    }

    pub fn write(&mut self, path: &str, bytes: Vec<u8>) -> bool {
        let place = self.place(path);
        let is_possible = !place.is_empty() && self.has_parent(&place) && !self.directories.contains(&place);
        if is_possible {
            self.contents.insert(place, bytes);
        }
        is_possible
    }

    pub fn remove(&mut self, path: &str) -> bool {
        let place = self.place(path);
        let start = format!("{place}/");
        let is_empty = !self.contents.keys().chain(&self.directories).any(|other| other.starts_with(&start));
        self.contents.remove(&place).is_some() || is_empty && !place.is_empty() && self.directories.remove(&place)
    }

    pub fn make_directory(&mut self, path: &str) -> bool {
        let place = self.place(path);
        self.has_parent(&place) && !self.contents.contains_key(&place) && self.directories.insert(place)
    }

    pub fn enter(&mut self, path: &str) -> bool {
        let place = self.place(path);
        let is_directory = self.directories.contains(&place);
        if is_directory {
            self.current = place;
        }
        is_directory
    }

    pub fn find(&self, path: &str) -> Option<Found> {
        let place = self.place(path);
        if self.directories.contains(&place) {
            return Some(Found::Directory);
        }
        self.contents.get(&place).map(|bytes| Found::File(bytes.len()))
    }

    pub fn list(&self) -> String {
        let start = if self.current.is_empty() { String::new() } else { format!("{}/", self.current) };
        let mut list = String::new();
        for (place, bytes) in &self.contents {
            if let Some(name) = place.strip_prefix(&start).filter(|name| !name.contains('/')) {
                list += &format!("{name} {}\n", bytes.len());
            }
        }
        for place in self.directories.iter().filter(|place| *place != "tmp") {
            if let Some(name) = place.strip_prefix(&start).filter(|name| !name.is_empty() && !name.contains('/')) {
                list += &format!("{name}/\n");
            }
        }
        list
    }
}
