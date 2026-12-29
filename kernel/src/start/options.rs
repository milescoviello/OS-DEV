use super::loader::LONGEST_LINE;

/// The boot loader's copy is in memory that programs get later.
#[derive(Clone)]
struct Line([u8; LONGEST_LINE]);

impl Default for Line {
    fn default() -> Self {
        Self([b' '; LONGEST_LINE])
    }
}

impl Line {
    fn copy(line: &[u8]) -> Self {
        let mut copy = Self::default();
        copy.0.iter_mut().zip(line).for_each(|(to, from)| *to = *from);
        copy
    }
}

macro_rules! options {
    ($($name:ident)*) => {
        #[derive(Clone, Default)]
        pub struct Options {
            $(pub $name: bool,)*
            pub screen: [u16; 2],
            line: Line,
        }

        impl Options {
            fn set(&mut self, name: &[u8]) {
                $(if name == stringify!($name).as_bytes() {
                    self.$name = true;
                })*
            }
        }
    };
}

options! {
    fatjournaltest faultvaddr featuretest gdbstub journalguest kstackover netcon nodisk nodma nogpu nonetdemo nousb
    nvexec polltrace probes readers selftest smeptest smpschedtest smpthreadtest unixverbose ustackover
    stucktest watchdog wxtest lxabitest lxask lxbash lxbuildtest lxclaudetest lxdesktop lxdns lxdrm lxedit
    lxgcctest lxgl lxgtk3 lxhist lxinettest lxjava lxmapcmp lxnettrace lxnodetest lxnvdrm lxout lxport
    lxstall lxstress lxtooltest ffshot ffshow fftest ffurl ffwl wlraw wltest
}

fn size(text: &[u8]) -> Option<[u16; 2]> {
    let (width, height) = str::from_utf8(text).ok()?.split_once(['x', 'X'])?;
    Some([width.parse().ok()?, height.parse().ok()?])
}

impl Options {
    pub fn parse(line: &[u8]) -> Self {
        let mut options = Self { line: Line::copy(line), ..Self::default() };
        for word in line.split(|&byte| byte == b' ') {
            match word.strip_prefix(b"fbres=") {
                Some(text) => options.screen = size(text).unwrap_or_default(),
                None => options.set(word),
            }
        }
        options
    }

    fn values(&self, name: &'static [u8]) -> impl Iterator<Item = &[u8]> {
        self.line.0.split(|&byte| byte == b' ').filter_map(move |word| word.strip_prefix(name))
    }

    pub fn variables(&self) -> impl Iterator<Item = &[u8]> {
        self.values(b"env=")
    }

    pub fn programs(&self) -> impl Iterator<Item = &[u8]> {
        self.values(b"run=")
    }

    pub fn root(&self) -> Option<&[u8]> {
        self.values(b"root=").last().filter(|name| !name.is_empty())
    }

    pub fn console_key(&self) -> Option<&[u8]> {
        self.values(b"netkey=").last().filter(|key| !key.is_empty())
    }

    pub fn trial(&self) -> Option<u64> {
        str::from_utf8(self.values(super::trial::OPTION).last()?).ok()?.parse().ok()
    }

    pub fn starts_browser(&self) -> bool {
        self.ffwl || self.ffshow || self.ffurl
    }

    pub fn starts_wayland(&self) -> bool {
        self.starts_browser() || self.fftest || self.wltest
    }

    pub fn asks_claude(&self) -> bool {
        self.lxask || self.lxbash || self.lxedit
    }

    pub fn starts_linux(&self) -> bool {
        self.starts_browser()
            || self.programs().next().is_some()
            || self.asks_claude()
            || self.lxabitest
            || self.lxbuildtest
            || self.lxclaudetest
            || self.lxdesktop
            || self.lxdns
            || self.lxgcctest
            || self.lxinettest
            || self.lxjava
            || self.lxmapcmp
            || self.lxnodetest
            || self.lxport
            || self.lxstress
            || self.lxtooltest
            || self.probes
            || self.ffshot
            || self.fftest
            || self.wltest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_whole_words() {
        let options = Options::parse(b"build/kernel32.elf nodma  nonetdemo lxgtk3 fbres=1280x800 env=A=B=C env=D=");
        assert!(options.nodma && options.nonetdemo && options.lxgtk3);
        assert!(!options.nodisk && !options.probes && !options.lxgl && !options.starts_linux());
        assert_eq!(options.screen, [1280, 800]);
        assert!(options.variables().eq([&b"A=B=C"[..], b"D="]));
    }

    #[test]
    fn a_program_on_the_line_starts_linux() {
        let options = Options::parse(b"nonetdemo run=/bin/sh,/start.sh");
        assert!(options.starts_linux() && options.programs().eq([&b"/bin/sh,/start.sh"[..]]));
    }

    #[test]
    fn a_root_has_a_name() {
        assert_eq!(Options::parse(b"nodisk root=work").root(), Some(&b"work"[..]));
        assert_eq!(Options::parse(b"nodisk root= notroot=x").root(), None);
    }

    #[test]
    fn a_browser_brings_what_it_needs() {
        let options = Options::parse(b"ffshow ffurl");
        assert!(options.starts_linux() && options.starts_wayland() && !options.probes);
    }
}
