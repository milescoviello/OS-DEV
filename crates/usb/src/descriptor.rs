const HEADER: usize = 9;
const INTERFACE: u8 = 4;
const ENDPOINT: u8 = 5;
const REPORTS: u8 = 0x21;
const REPORT_LAYOUT: u8 = 0x22;
const ENDPOINT_COMPANION: u8 = 0x30;
const FROM_DEVICE: u8 = 0x80;

pub const POINTER_OR_KEYBOARD: u8 = 0x03;
pub const BOOT_KEYBOARD: [u8; 3] = [POINTER_OR_KEYBOARD, 0x01, 0x01];
pub const DISK: [u8; 3] = [0x08, 0x06, 0x50];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Bulk = 2,
    Interrupt = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub number: u8,
    pub is_from_device: bool,
    pub max_packet: u16,
    /// Only devices with USB 3 have one, and send so many packets after the first without waiting for an answer.
    pub burst: u8,
    /// Each packet carries the opposite of the one before, so that both sides notice a repeated one.
    pub toggle: bool,
    /// In milliseconds for slow devices, and as a power of two of an eighth of that for fast ones.
    pub interval: u8,
}

impl Endpoint {
    pub fn address(&self) -> u8 {
        self.number | if self.is_from_device { FROM_DEVICE } else { 0 }
    }
}

/// The bytes come from the device, so a length in them can be anything.
#[derive(Clone, Copy)]
pub struct Configuration<'a>(&'a [u8]);

#[derive(Clone, Copy)]
pub struct Interface<'a> {
    pub number: u8,
    /// An interface can be there more than once, with other endpoints each time. The first is in use after a reset.
    pub alternative: u8,
    pub class: [u8; 3],
    rest: &'a [u8],
}

fn descriptors(mut bytes: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    core::iter::from_fn(move || {
        let len = usize::from(*bytes.first()?);
        let descriptor = bytes.get(..len).filter(|_| len >= 2)?;
        bytes = &bytes[len..];
        Some((descriptor, bytes))
    })
}

impl<'a> Configuration<'a> {
    pub const MOST_BYTES: usize = 1024;

    pub fn total_len(header: &[u8; HEADER]) -> Option<usize> {
        let len = usize::from(u16::from_le_bytes([header[2], header[3]]));
        (len >= HEADER).then_some(len.min(Self::MOST_BYTES))
    }

    pub fn new(bytes: &'a [u8]) -> Option<Self> {
        (bytes.len() >= HEADER).then_some(Self(bytes))
    }

    pub fn value(&self) -> u8 {
        self.0[5]
    }

    pub fn interfaces(&self) -> impl Iterator<Item = Interface<'a>> + use<'a> {
        descriptors(self.0).filter_map(|(descriptor, rest)| match descriptor {
            &[_, INTERFACE, number, alternative, _, class, subclass, protocol, ..] => {
                Some(Interface { number, alternative, class: [class, subclass, protocol], rest })
            }
            _ => None,
        })
    }
}

impl<'a> Interface<'a> {
    pub fn endpoints(self) -> impl Iterator<Item = (Endpoint, Transfer)> + use<'a> {
        let own = descriptors(self.rest).take_while(|(own, _)| own[1] != INTERFACE);
        own.filter_map(|(descriptor, next)| Endpoint::read(descriptor, next))
    }
}

impl Endpoint {
    fn read(descriptor: &[u8], next: &[u8]) -> Option<(Self, Transfer)> {
        let &[_, ENDPOINT, address, attributes, low, high, interval, ..] = descriptor else { return None };
        let transfer = match attributes & 3 {
            2 => Transfer::Bulk,
            3 => Transfer::Interrupt,
            _ => return None,
        };
        let endpoint = Self {
            number: address & 0x0F,
            is_from_device: address & FROM_DEVICE != 0,
            max_packet: u16::from_le_bytes([low, high]) & 0x07FF,
            burst: if let &[_, ENDPOINT_COMPANION, burst, ..] = next { burst } else { 0 },
            toggle: false,
            interval,
        };
        Some((endpoint, transfer))
    }
}

impl Interface<'_> {
    fn own_descriptors(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        descriptors(self.rest).take_while(|(own, _)| own[1] != INTERFACE)
    }

    pub fn len_of_report_layout(&self) -> Option<u16> {
        self.own_descriptors().find_map(|(descriptor, _)| match descriptor {
            &[_, REPORTS, _, _, _, _, REPORT_LAYOUT, low, high, ..] => Some(u16::from_le_bytes([low, high])),
            _ => None,
        })
    }

    pub fn endpoint(&self, transfer: Transfer, is_from_device: bool) -> Option<Endpoint> {
        self.own_descriptors()
            .filter_map(|(descriptor, next)| Endpoint::read(descriptor, next))
            .filter(|(_, own)| *own == transfer)
            .map(|(endpoint, _)| endpoint)
            .find(|endpoint| endpoint.is_from_device == is_from_device && endpoint.number != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYBOARD_AND_DISK: &[u8] = &[
        9, 2, 57, 0, 2, 7, 0, 0xA0, 50, 9, 4, 0, 0, 1, 3, 1, 1, 0, 9, 0x21, 0x11, 1, 0, 1, 0x22, 63, 0, 7, 5, 0x81, 3,
        8, 0, 10, 9, 4, 3, 0, 2, 8, 6, 0x50, 0, 7, 5, 0x82, 2, 0, 2, 0, 7, 5, 0x04, 2, 64, 0, 0,
    ];

    #[test]
    fn interfaces_are_found_with_their_own_endpoints() {
        let configuration = Configuration::new(KEYBOARD_AND_DISK).unwrap();
        assert_eq!(configuration.value(), 7);
        let [keyboard, disk]: [Interface; 2] =
            [BOOT_KEYBOARD, DISK].map(|class| configuration.interfaces().find(|own| own.class == class).unwrap());
        let endpoint = |number, is_from_device, max_packet, interval| {
            Some(Endpoint { number, is_from_device, max_packet, burst: 0, toggle: false, interval })
        };
        assert_eq!((keyboard.len_of_report_layout(), disk.len_of_report_layout()), (Some(63), None));
        assert_eq!((keyboard.number, disk.number), (0, 3));
        assert_eq!(keyboard.endpoint(Transfer::Interrupt, true), endpoint(1, true, 8, 10));
        assert_eq!(keyboard.endpoint(Transfer::Bulk, true), None);
        assert_eq!(disk.endpoint(Transfer::Bulk, true), endpoint(2, true, 512, 0));
        assert_eq!(disk.endpoint(Transfer::Bulk, false), endpoint(4, false, 64, 0));
        assert_eq!(disk.endpoint(Transfer::Bulk, false).unwrap().address(), 0x04);
    }

    #[test]
    fn a_disk_with_usb_3_says_how_much_it_sends_at_once() {
        let bytes = [
            9, 2, 44, 0, 1, 1, 0, 0x80, 0, 9, 4, 0, 0, 2, 8, 6, 0x50, 0, 7, 5, 0x81, 2, 0, 4, 0, 6, 0x30, 15, 0, 0, 0,
            7, 5, 0x02, 2, 0, 4, 0, 6, 0x30, 3, 0, 0, 0,
        ];
        let disk = Configuration::new(&bytes).unwrap().interfaces().next().unwrap();
        let burst =
            |is_from_device| disk.endpoint(Transfer::Bulk, is_from_device).map(|own| (own.max_packet, own.burst));
        assert_eq!([true, false].map(burst), [Some((1024, 15)), Some((1024, 3))]);
    }

    #[test]
    fn damaged_descriptors_end_the_search() {
        let mut bytes = [0; 57];
        for cut in 0..KEYBOARD_AND_DISK.len() {
            for damage in [0, 1, 2, 5, 60, 255] {
                bytes.copy_from_slice(KEYBOARD_AND_DISK);
                bytes[cut] = damage;
                for part in [&bytes[..], &bytes[..cut]] {
                    let Some(configuration) = Configuration::new(part) else { continue };
                    for interface in configuration.interfaces() {
                        interface.endpoint(Transfer::Bulk, true);
                        interface.endpoint(Transfer::Interrupt, false);
                    }
                }
            }
        }
        assert_eq!(Configuration::total_len(&[9, 2, 8, 0, 1, 1, 0, 0, 0]), None);
        assert_eq!(Configuration::total_len(&[9, 2, 0, 9, 1, 1, 0, 0, 0]), Some(Configuration::MOST_BYTES));
    }
}
