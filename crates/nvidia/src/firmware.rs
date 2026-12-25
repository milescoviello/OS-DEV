use alloc::vec::Vec;

pub trait Files {
    fn read(&mut self, name: &str) -> Option<Vec<u8>>;
}

const MAGIC: u32 = 0x10DE;
const BLOCK: u32 = 256;
const IMAGE_ALIGNMENT: u32 = 4096;
const SIGNATURE_WORDS: usize = 48;
const MOST_BYTES: u32 = 8 << 20;
const MOST_LOADER_BYTES: u32 = 0x2_0000;
const MOST_TAG: u32 = 0xFF_FFFF;

pub const GRAPHICS_FRONT: u32 = 2;
pub const GRAPHICS_CLUSTER: u32 = 3;
pub const SECURE: u32 = 7;
const CLUSTER_FLAGS: u32 = 0x8;

const HEADER_WORDS: usize = 6;
const MOST_HEADERS: u32 = 11;
const HEADERS_BYTES: u32 = MOST_HEADERS * HEADER_WORDS as u32 * 4;
const DESCRIPTION_WORDS: usize = 12;
const LAYOUT_BYTES: u32 = (SIGNATURE_WORDS + DESCRIPTION_WORDS) as u32 * 4;
const VERSION_IN_SIGNATURE: usize = 20;

pub type LoaderSettings = [u32; 21];

fn words<const COUNT: usize>(bytes: &[u8], at: u32) -> Option<[u32; COUNT]> {
    let bytes = bytes.get(at as usize..)?.get(..COUNT * 4)?;
    let mut words = [0; COUNT];
    for (word, bytes) in words.iter_mut().zip(bytes.as_chunks().0) {
        *word = u32::from_le_bytes(*bytes);
    }
    Some(words)
}

fn part(bytes: &[u8], at: u32, len: u32) -> Option<&[u8]> {
    bytes.get(at as usize..)?.get(..len as usize)
}

fn aligned(bytes: u32, alignment: u32) -> Option<u32> {
    bytes.checked_next_multiple_of(alignment).filter(|&bytes| bytes <= MOST_BYTES)
}

pub struct Program {
    pub id: u32,
    flags: u32,
    pub image: Vec<u8>,
    signature: [u32; SIGNATURE_WORDS],
    loader_bytes: u32,
    loader_place: u32,
    start: u32,
    bytes: u32,
    entry: u32,
    code: (u32, u32),
    data: (u32, u32),
}

impl Program {
    fn graphics(files: &mut dyn Files, id: u32, names: [&str; 4]) -> Option<Self> {
        let [loader, code, data, signature] = names.map(|name| files.read(name));
        let (loader, code, data, signature) = (loader?, code?, data?, signature?);
        let [header, loader_at] = words(&loader, 12)?;
        let [tag, _, _, loader_bytes] = words(&loader, header)?;
        let loader_bytes = aligned(loader_bytes, BLOCK)?;
        let [code_bytes, data_bytes] = [&code, &data].map(|bytes| aligned(u32::try_from(bytes.len()).ok()?, BLOCK));
        let (code_bytes, data_bytes) = (code_bytes?, data_bytes?);
        let loader = loader.get(loader_at as usize..)?;
        let loader = &loader[..loader.len().min(loader_bytes as usize)];
        let mut image = Vec::new();
        image.try_reserve_exact((loader_bytes + code_bytes + data_bytes) as usize).ok()?;
        for (piece, bytes) in [(loader, loader_bytes), (&code, code_bytes), (&data, data_bytes)] {
            let end = image.len() + bytes as usize;
            image.extend_from_slice(piece);
            image.resize(end, 0);
        }
        Some(Self {
            id,
            flags: if id == GRAPHICS_CLUSTER { CLUSTER_FLAGS } else { 0 },
            image,
            signature: words(&signature, 0).filter(|words| signature.len() == size_of_val(words))?,
            loader_bytes,
            loader_place: tag << 8,
            start: loader_bytes,
            bytes: code_bytes + data_bytes,
            entry: 0,
            code: (0, code_bytes),
            data: (code_bytes, data_bytes),
        })
    }

    fn secure(files: &mut dyn Files) -> Option<Self> {
        let [signature, image, description] =
            ["sec2/sig.bin", "sec2/image.bin", "sec2/desc.bin"].map(|name| files.read(name));
        let (signature, image, description) = (signature?, image?, description?);
        let [loader_bytes, loader_place, _, start, bytes, _, entry, _, code_at, code_bytes, data_at, data_bytes] =
            words(&description, 84)?;
        for (at, len) in [(code_at, code_bytes), (data_at, data_bytes), (0, bytes)] {
            part(&image, start.checked_add(at)?, len)?;
        }
        Some(Self {
            id: SECURE,
            flags: 0,
            signature: words(&signature, 0).filter(|words| signature.len() == size_of_val(words))?,
            loader_bytes: aligned(loader_bytes, BLOCK)?,
            loader_place,
            start,
            bytes: aligned(bytes, BLOCK)?,
            entry,
            code: (code_at, code_bytes),
            data: (data_at, data_bytes),
            image,
        })
    }

    fn description(&self, place: &Place) -> Option<[u32; DESCRIPTION_WORDS]> {
        let code_end = aligned(self.data.0, BLOCK)? + self.loader_bytes;
        Some([
            place.image,
            code_end,
            (self.bytes + self.loader_bytes).checked_sub(code_end)?,
            self.loader_bytes,
            self.loader_place,
            place.settings,
            BLOCK,
            self.start + self.code.0,
            self.code.1,
            self.start + self.data.0,
            self.data.1,
            self.flags,
        ])
    }

    fn settings(&self, image: u32) -> LoaderSettings {
        const FROM_PHYSICAL_MEMORY: u32 = 6;
        const ARGUMENTS: u32 = 0x0100_0000;
        let is_secure = self.id == SECURE;
        let mut settings = [0; 21];
        settings[8] = if is_secure { FROM_PHYSICAL_MEMORY } else { 0 };
        settings[9] = image + self.start;
        settings[11] = self.code.0;
        settings[12] = self.code.1;
        settings[15] = self.entry;
        settings[16] = image + self.start + self.data.0;
        settings[18] = self.data.1;
        if is_secure {
            settings[19..].copy_from_slice(&[1, ARGUMENTS]);
        }
        settings
    }
}

struct Place {
    layout: u32,
    image: u32,
    settings: u32,
}

/// The region has two halves of the same size: the driver fills the first one, and the signed loader copies what it has
/// checked to the second one.
pub struct Region {
    places: [Place; 3],
    bytes: u32,
    pub half: u32,
}

impl Region {
    const START: u32 = 0x2000_0000;
    const HALF_ALIGNMENT: u32 = 0x4_0000;

    fn new(programs: &[Program; 3]) -> Option<Self> {
        let mut end = aligned(HEADERS_BYTES, BLOCK)? + BLOCK;
        let places = programs.each_ref().map(|program| {
            let layout = aligned(end, BLOCK)?;
            let image = aligned(layout + LAYOUT_BYTES, IMAGE_ALIGNMENT)?;
            let settings = aligned(image.checked_add(u32::try_from(program.image.len()).ok()?)?, BLOCK)?;
            end = settings + BLOCK;
            Some(Place { layout, image, settings })
        });
        let [first, second, third] = places;
        Some(Self { places: [first?, second?, third?], bytes: end, half: aligned(end, Self::HALF_ALIGNMENT)? })
    }

    pub const fn draft(&self) -> u32 {
        Self::START
    }

    pub fn protected(&self) -> (u32, u32) {
        let start = Self::START + self.half;
        (start, start + self.half)
    }

    pub fn write(&self, memory: &mut crate::memory::VideoMemory, programs: &[Program; 3]) -> Option<()> {
        const NO_MORE: u32 = u32::MAX;
        const HAS_STATUS: u32 = 1;
        let draft = Self::START;
        memory.clear(draft, self.bytes);
        for (index, (program, place)) in (0..).zip(programs.iter().zip(&self.places)) {
            let version = program.signature[VERSION_IN_SIGNATURE];
            let is_loaded_later = u32::from(program.id != SECURE);
            let header: [u32; HEADER_WORDS] = [program.id, place.layout, SECURE, is_loaded_later, version, HAS_STATUS];
            memory.write_all(draft + index * size_of_val(&header) as u32, header);
            memory.write_all(draft + place.layout, program.signature.into_iter().chain(program.description(place)?));
            memory.write_bytes(draft + place.image, &program.image);
            memory.write_all(draft + place.settings, program.settings(self.protected().0 + place.image));
        }
        memory.write(draft + programs.len() as u32 * HEADER_WORDS as u32 * 4, NO_MORE);
        Some(())
    }
}

/// The program that NVIDIA signed. It runs with more rights than the driver has, and only it can protect a region.
pub struct SignedLoader {
    pub image: Vec<u8>,
    signature_place: u32,
    signatures: [Vec<u8>; 2],
    open_code: (u32, u32),
    secure_code: (u32, u32),
    data: (u32, u32),
}

impl SignedLoader {
    const SETTINGS: u32 = 0x210;
    const SETTINGS_WORDS: usize = 11;

    fn read(file: &[u8]) -> Option<Self> {
        let [magic, _, _, header, image_at, image_bytes] = words(file, 0)?;
        let [debug, _, production, signature_bytes, place_at, skipped_at, parts_at] = words(file, header)?;
        let ([signature_place], [skipped]) = (words(file, place_at)?, words(file, skipped_at)?);
        let [open_at, open_bytes, data_at, data_bytes, programs, secure_at] = words(file, parts_at)?;
        let [secure_bytes] = words(file, parts_at.checked_add(20)?.checked_add(programs.checked_mul(4)?)?)?;
        let image = part(file, image_at, image_bytes).filter(|_| magic == MAGIC && image_bytes <= MOST_LOADER_BYTES)?;
        part(image, signature_place, signature_bytes)?;
        part(image, data_at.checked_add(Self::SETTINGS)?, Self::SETTINGS_WORDS as u32 * 4)?;
        let signature = |at: u32| Some(part(file, at.checked_add(skipped)?, signature_bytes)?.to_vec());
        Some(Self {
            image: image.to_vec(),
            signature_place,
            signatures: [signature(production)?, signature(debug)?],
            open_code: (open_at, open_bytes),
            secure_code: (secure_at.checked_next_multiple_of(BLOCK)?, secure_bytes),
            data: (data_at, data_bytes),
        })
    }

    pub fn sign(&mut self, is_debug_card: bool) {
        let signature = &self.signatures[usize::from(is_debug_card)];
        self.image[self.signature_place as usize..][..signature.len()].copy_from_slice(signature);
    }

    pub fn set_region(&mut self, region: &Region) {
        const REGIONS: u32 = 2;
        const NUMBER: u32 = 1;
        const READERS: u32 = 0xF;
        const WRITERS: u32 = 0xC;
        const CLIENTS: u32 = 0x2;
        let (start, end) = region.protected();
        let at = (self.data.0 + Self::SETTINGS) as usize;
        let settings =
            [(0, NUMBER), (3, REGIONS), (4, start >> 8), (5, end >> 8), (6, NUMBER), (7, READERS), (8, WRITERS)];
        for (index, value) in settings.into_iter().chain([(9, CLIENTS), (10, region.draft() >> 8)]) {
            self.image[at + index * 4..][..4].copy_from_slice(&value.to_le_bytes());
        }
    }

    pub fn settings(&self, address: u32) -> LoaderSettings {
        const FROM_PAGES: u32 = 1;
        let mut settings = [0; 21];
        settings[8] = FROM_PAGES;
        settings[9] = address;
        settings[11..15].copy_from_slice(&[self.open_code.0, self.open_code.1, self.secure_code.0, self.secure_code.1]);
        settings[16] = address + self.data.0;
        settings[18] = self.data.1;
        settings
    }
}

pub struct BootLoader {
    pub code: Vec<u32>,
    pub tag: u32,
}

impl BootLoader {
    fn read(file: &[u8]) -> Option<Self> {
        let [magic, _, _, header, code_at] = words(file, 0)?;
        let [tag, _, skipped, bytes] = words(file, header)?;
        let code = part(file, code_at.checked_add(skipped)?, bytes).filter(|_| magic == MAGIC && tag <= MOST_TAG)?;
        Some(Self { code: code.as_chunks().0.iter().copied().map(u32::from_le_bytes).collect(), tag })
    }
}

pub struct Firmware {
    pub programs: [Program; 3],
    pub region: Region,
    pub loader: SignedLoader,
    pub boot: BootLoader,
}

impl Firmware {
    pub fn load(files: &mut dyn Files) -> Option<Self> {
        const FRONT: [&str; 4] = ["gr/fecs_bl.bin", "gr/fecs_inst.bin", "gr/fecs_data.bin", "gr/fecs_sig.bin"];
        const CLUSTER: [&str; 4] = ["gr/gpccs_bl.bin", "gr/gpccs_inst.bin", "gr/gpccs_data.bin", "gr/gpccs_sig.bin"];
        let programs = [
            Program::graphics(files, GRAPHICS_FRONT, FRONT)?,
            Program::graphics(files, GRAPHICS_CLUSTER, CLUSTER)?,
            Program::secure(files)?,
        ];
        let region = Region::new(&programs)?;
        let loader = SignedLoader::read(&files.read("acr/ucode_load.bin")?)?;
        Some(Self { programs, region, loader, boot: BootLoader::read(&files.read("acr/bl.bin")?)? })
    }
}
