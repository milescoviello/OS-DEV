macro_rules! options {
    ($($name:ident)*) => {
        #[derive(Clone, Default)]
        pub struct Options {
            $(pub $name: bool,)*
            pub screen: [u16; 2],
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
    fatjournaltest faultvaddr featuretest gdbstub glverbose journalguest kstackover netcon nodisk nodma nonetdemo
    nvexec polltrace probes readers selftest smeptest smpschedtest smpthreadtest unixverbose ustackover
    watchdog wxtest lxabitest lxask lxbash lxbuildtest lxclaudetest lxdesktop lxdns lxdrm lxedit
    lxgcctest lxgl lxgtk3 lxhist lxinettest lxjava lxmapcmp lxnettrace lxnodetest lxnvdrm lxout lxport
    lxstress lxtooltest ffgpu ffshot ffshow fftest ffurl ffwl wlraw wltest
}

fn size(text: &[u8]) -> Option<[u16; 2]> {
    let (width, height) = str::from_utf8(text).ok()?.split_once(['x', 'X'])?;
    Some([width.parse().ok()?, height.parse().ok()?])
}

impl Options {
    pub fn parse(line: &[u8]) -> Self {
        let mut options = Self::default();
        for word in line.split(|&byte| byte == b' ') {
            match word.strip_prefix(b"fbres=") {
                Some(text) => options.screen = size(text).unwrap_or_default(),
                None => options.set(word),
            }
        }
        options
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
        let options = Options::parse(b"build/kernel32.elf nodma  nonetdemo lxgtk3 fbres=1280x800");
        assert!(options.nodma && options.nonetdemo && options.lxgtk3);
        assert!(!options.nodisk && !options.probes && !options.lxgl && !options.starts_linux());
        assert_eq!(options.screen, [1280, 800]);
    }

    #[test]
    fn a_browser_brings_what_it_needs() {
        let options = Options::parse(b"ffshow ffurl");
        assert!(options.starts_linux() && options.starts_wayland() && !options.probes);
    }
}
