use super::Arguments;
use super::errors::*;
use crate::audio::{self, FRAMES_PER_SECOND, volume};
use crate::descriptors::sound::{FRAME_BYTES, Sound};
use crate::lock::with_interrupts;
use crate::task;

const DROP: u64 = 0x5000;
const FINISH: u64 = 0x5001;
const SPEED: u64 = 0xC004_5002;
const IS_STEREO: u64 = 0xC004_5003;
const PART_SIZE: u64 = 0xC004_5004;
const FORMAT: u64 = 0xC004_5005;
const CHANNELS: u64 = 0xC004_5006;
const START: u64 = 0x5008;
const PARTS: u64 = 0xC004_500A;
const FORMATS: u64 = 0x8004_500B;
const ROOM: u64 = 0x8010_500C;
const RECORDED: u64 = 0x8010_500D;
const WAITING: u64 = 0x8004_5017;

const GET_VOLUME: u64 = 0x8004_5018;
const SET_VOLUME: u64 = 0xC004_5018;
const GET_MASTER_VOLUME: u64 = 0x8004_4D00;
const SET_MASTER_VOLUME: u64 = 0xC004_4D00;

const BOTH_SIDES: i32 = 0x101;
const SIGNED_16_BIT: i32 = 0x10;
const LOOK_AGAIN_MS: u64 = 10;

/// The interface of OSS. It has the driver answer with what it does when a program asks for something else, so there is
/// one speed and one format here.
pub fn control(a: &Arguments, sound: &Sound, request: u64) -> Result<(), Errno> {
    let (bytes, count) = sound.parts();
    match request {
        SPEED => a.write(2, FRAMES_PER_SECOND as i32),
        IS_STEREO => a.write(2, 1i32),
        CHANNELS => a.write(2, 2i32),
        FORMAT | FORMATS => a.write(2, SIGNED_16_BIT),
        PART_SIZE => a.write(2, bytes as i32),
        PARTS => {
            let asked = a.read::<i32>(2)?.cast_unsigned();
            let (size, count) = ((asked & 0xFFFF).clamp(6, 15), (asked >> 16).clamp(2, 32));
            let count = sound.set_parts(1 << size, count as usize);
            a.write(2, (count << 16) as i32 | size.cast_signed())
        }
        ROOM => {
            let room = sound.room();
            a.write(2, [(room / bytes) as i32, count as i32, bytes as i32, room as i32])
        }
        RECORDED => {
            let recorded = audio::recorded() * FRAME_BYTES;
            a.write(2, [(recorded / bytes) as i32, count as i32, bytes as i32, recorded as i32])
        }
        WAITING => a.write(2, sound.waiting() as i32),
        DROP => {
            sound.drop_waiting();
            Ok(())
        }
        FINISH => {
            while !sound.is_over() {
                with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
            }
            Ok(())
        }
        START => Ok(()),
        GET_VOLUME | GET_MASTER_VOLUME => a.write(2, i32::from(volume::get()) * BOTH_SIDES),
        SET_VOLUME | SET_MASTER_VOLUME => {
            volume::set((a.read::<i32>(2)? & 0xFF).min(volume::LOUDEST.into()) as u8);
            a.write(2, i32::from(volume::get()) * BOTH_SIDES)
        }
        _ => Err(EINVAL),
    }
}
