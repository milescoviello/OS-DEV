use guests::controls::field::*;
use guests::decode::{MOST_BYTES, State, Undecoded, decode};
use guests::emulate::{Memory, run};
use guests::paging::{Access, Paging, Refused};

use super::cpu::{Cpu, Inner, Waits};
use super::memory::{GuestTables, Machine};
use super::shared_page::Leaving;
use crate::log;
use crate::memory::PAGE;

const NOT_EMULATED: u32 = 1;

enum Stop {
    PageFault { address: u64, error: u32 },
    WaitsForDevice { address: u64, bytes: usize },
    Nothing,
}

struct GuestMemory<'a> {
    machine: &'a Machine,
    paging: Paging,
    is_user: bool,
    answer: Option<(u64, u64)>,
    written: Option<(u64, usize, u64)>,
    chips: Option<(&'a Cpu, u64)>,
}

impl GuestMemory<'_> {
    fn translate(&self, address: u64, is_write: bool, is_fetch: bool) -> Result<u64, Stop> {
        let access = Access { is_write, is_user: self.is_user, is_fetch };
        self.paging.translate(&mut GuestTables(self.machine), address, access).map_err(|refused| match refused {
            Refused::PageFault(error) => Stop::PageFault { address, error },
            Refused::NoSuchMemory => Stop::Nothing,
        })
    }

    fn read_bytes(&self, address: u64, out: &mut [u8], is_fetch: bool) -> Result<(), Stop> {
        let mut done = 0;
        while done < out.len() {
            let at = address.wrapping_add(done as u64);
            let part = (out.len() - done).min((PAGE - at % PAGE) as usize);
            let physical = self.translate(at, false, is_fetch)?;
            let is_read = self.machine.read(physical, &mut out[done..done + part]);
            is_read.then_some(()).ok_or(Stop::Nothing)?;
            done += part;
        }
        Ok(())
    }

    fn write_bytes(&self, address: u64, data: &[u8]) -> Result<(), Stop> {
        let mut done = 0;
        while done < data.len() {
            let at = address.wrapping_add(done as u64);
            let part = (data.len() - done).min((PAGE - at % PAGE) as usize);
            let physical = self.translate(at, true, false)?;
            self.machine.write(physical, &data[done..done + part]).then_some(()).ok_or(Stop::Nothing)?;
            done += part;
        }
        Ok(())
    }

    /// A device sees an access as a whole, so one that goes over the end of a page has no meaning for it.
    fn device_at(&self, address: u64, bytes: usize, is_write: bool) -> Result<Option<u64>, Stop> {
        let physical = self.translate(address, is_write, false)?;
        if self.machine.is_memory(physical, is_write) {
            return Ok(None);
        }
        if address % PAGE + bytes as u64 > PAGE { Err(Stop::Nothing) } else { Ok(Some(physical)) }
    }
}

impl Memory for GuestMemory<'_> {
    type Stop = Stop;

    fn read(&mut self, address: u64, bytes: usize) -> Result<u64, Stop> {
        if let Some(address) = self.device_at(address, bytes, false)? {
            if let Some((cpu, apic_base)) = self.chips
                && let Some(value) = cpu.machine.read_chip(&cpu.seat, apic_base, address)
            {
                return Ok(u64::from(value) >> (8 * (address % 4)) & guests::arithmetic::mask(bytes));
            }
            return match self.answer {
                Some((answered, value)) if answered == address => Ok(value & guests::arithmetic::mask(bytes)),
                _ => Err(Stop::WaitsForDevice { address, bytes }),
            };
        }
        let mut value = [0; 8];
        self.read_bytes(address, &mut value[..bytes], false)?;
        Ok(u64::from_le_bytes(value))
    }

    fn write(&mut self, address: u64, bytes: usize, value: u64) -> Result<(), Stop> {
        if let Some(address) = self.device_at(address, bytes, true)? {
            if let Some((cpu, apic_base)) = self.chips.filter(|_| address.is_multiple_of(4))
                && cpu.machine.write_chip(&cpu.seat, cpu.number, apic_base, address, value as u32).is_some()
            {
                return Ok(());
            }
            self.written = Some((address, bytes, value));
            return Ok(());
        }
        self.write_bytes(address, &value.to_le_bytes()[..bytes])
    }
}

impl Cpu {
    fn memory<'a>(&'a self, inner: &Inner, paging: Paging, is_user: bool) -> GuestMemory<'a> {
        GuestMemory {
            machine: &self.machine,
            paging,
            is_user,
            answer: inner.answer,
            written: None,
            chips: self.has_chips.then_some((self, inner.apic_base)),
        }
    }

    fn not_emulated(&self, state: &State, code: &[u8]) -> Leaving {
        log!("[guests] an instruction at {:#x} uses a device in a way that is not known: {code:02x?}", state.rip);
        Leaving::Unknown { kind: NOT_EMULATED, details: [state.rip, 0] }
    }

    fn step(&self, state: &mut State, memory: &mut GuestMemory) -> Result<(), Result<Stop, Leaving>> {
        let start = state.rip.wrapping_add(if state.mode == guests::decode::Mode::Bits64 {
            0
        } else {
            state.bases_of_es_cs_ss_ds_fs_gs[1]
        });
        let mut code = [0; MOST_BYTES];
        let in_page = ((PAGE - start % PAGE) as usize).min(MOST_BYTES);
        memory.read_bytes(start, &mut code[..in_page], true).map_err(Ok)?;
        let mut instruction = decode(state, &code[..in_page]);
        if instruction == Err(Undecoded::IsCutOff) && in_page < MOST_BYTES {
            memory.read_bytes(start + in_page as u64, &mut code[in_page..], true).map_err(Ok)?;
            instruction = decode(state, &code);
        }
        let instruction = instruction.map_err(|_| Err(self.not_emulated(state, &code)))?;
        run(state, memory, &instruction).map_err(|stop| match stop {
            Stop::Nothing => Err(self.not_emulated(state, &code)),
            stop => Ok(stop),
        })
    }

    pub fn emulate(&self, inner: &mut Inner) -> Option<Leaving> {
        const RING: u32 = 5;
        const SS_RIGHTS: u32 = GUEST_ES_RIGHTS + 4;
        let failed = Leaving::Unknown { kind: NOT_EMULATED, details: [0; 2] };
        let Some(session) = inner.session(self.support) else { return Some(failed) };
        let (mut state, paging) = (inner.state(&session), Inner::paging(&session));
        let is_user = session.get(SS_RIGHTS) >> RING & 3 == 3;
        drop(session);
        let mut memory = self.memory(inner, paging, is_user);
        let result = self.step(&mut state, &mut memory);
        let written = memory.written;
        match result {
            Ok(()) => {
                inner.answer = None;
                let Some(session) = inner.session(self.support) else { return Some(failed) };
                inner.set_state(&session, &state);
                inner.note_state(&session);
                written.map(|(address, bytes, value)| Leaving::Device {
                    address,
                    bytes: bytes as u32,
                    value,
                    is_write: true,
                })
            }
            Err(Ok(Stop::PageFault { address, error })) => {
                inner.answer = None;
                inner.page_fault(address, error);
                None
            }
            Err(Ok(Stop::WaitsForDevice { address, bytes })) => {
                inner.waits = Waits::Device { address, bytes };
                Some(Leaving::Device { address, bytes: bytes as u32, value: 0, is_write: false })
            }
            Err(Ok(Stop::Nothing)) => Some(self.not_emulated(&state, &[])),
            Err(Err(leaving)) => Some(leaving),
        }
    }

    pub fn copy_strings(
        &self,
        inner: &mut Inner,
        address: u64,
        data: &mut [u8],
        is_in: bool,
    ) -> Result<(), Option<Leaving>> {
        const RING: u32 = 5;
        const SS_RIGHTS: u32 = GUEST_ES_RIGHTS + 4;
        let session = inner.session(self.support).ok_or(None)?;
        let (state, paging) = (inner.state(&session), Inner::paging(&session));
        let is_user = session.get(SS_RIGHTS) >> RING & 3 == 3;
        drop(session);
        let memory = self.memory(inner, paging, is_user);
        let result = if is_in { memory.write_bytes(address, data) } else { memory.read_bytes(address, data, false) };
        result.map_err(|stop| match stop {
            Stop::PageFault { address, error } => {
                inner.page_fault(address, error);
                None
            }
            _ => Some(self.not_emulated(&state, &[])),
        })
    }
}
