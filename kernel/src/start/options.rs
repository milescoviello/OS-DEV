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
    bcachesmall diskbench fatjournaltest faultvaddr featuretest gdbstub glverbose journalguest kstackover netcon nodisk
    nodma nodmawrite noflush nonetdemo noprobes nvexec polltrace probes readers selftest smeptest smpschedtest
    smpthreadtest unixverbose ustackover watchdog wdhang wxtest
    lxabitest lxask lxbash lxbuildtest lxcagetest lxclaudetest lxdesktop lxdns lxdrm lxedit lxfaulttest lxfulltest
    lxgcctest lxgl lxgtk lxgtk3 lxhist lxinettest lxjava lxkeys lxmapcmp lxnettrace lxnodetest lxnogc lxnogen lxnojit
    lxnvdrm lxout lxport lxsigctx lxstress lxtooltest
    ffalone ffdata ffe10s ffgl ffgpu ffimlog ffimsimple ffin ffmozlog ffnav ffnavlog ffnet ffnowr ffshot ffshow fftest
    ffurl ffwl gtksub wlmt wlraw wlspy wltest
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
        self.ffwl || self.ffshow || self.ffnet || self.ffurl || self.ffin || self.ffnav || self.gtksub
    }

    pub fn starts_wayland(&self) -> bool {
        (self.starts_browser() || self.fftest || self.wltest) && !self.ffalone
    }

    pub fn asks_claude(&self) -> bool {
        self.lxask || self.lxbash || self.lxedit
    }

    pub fn starts_probes(&self) -> bool {
        self.probes || !(self.noprobes || self.starts_browser() || self.asks_claude())
    }

    pub fn starts_linux(&self) -> bool {
        self.starts_browser()
            || self.asks_claude()
            || self.lxabitest
            || self.lxbuildtest
            || self.lxcagetest
            || self.lxclaudetest
            || self.lxdesktop
            || self.lxdns
            || self.lxfaulttest
            || self.lxfulltest
            || self.lxgcctest
            || self.lxinettest
            || self.lxjava
            || self.lxmapcmp
            || self.lxnodetest
            || self.lxport
            || self.lxsigctx
            || self.lxstress
            || self.lxtooltest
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
        let options = Options::parse(b"build/kernel32.elf nodmawrite  noprobes lxgtk3 fbres=1280x800");
        assert!(options.nodmawrite && options.noprobes && options.lxgtk3);
        assert!(!options.nodma && !options.probes && !options.lxgtk && !options.starts_linux());
        assert_eq!(options.screen, [1280, 800]);
    }

    #[test]
    fn a_browser_brings_what_it_needs_and_no_probes() {
        let options = Options::parse(b"ffshow ffurl");
        assert!(options.starts_linux() && options.starts_wayland() && !options.starts_probes());
        assert!(Options::parse(b"ffshow probes").starts_probes());
    }
}
