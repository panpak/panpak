// SPDX-License-Identifier: MIT OR Apache-2.0
//! The filter in front of the sound server of Panpak where PipeWire is older than 1.1.81 (PANPAK-FORMAT.md §9.2, THREAT-MODEL.md KL-30): there a client of the PulseAudio
//! protocol can make the server load modules, which run outside the sandbox. It can go when no such PipeWire is supported any more.
//!
//! The filter writes no packet and holds none. In the bytes from the app it changes the number of the commands that load and unload a module into one that no client sends;
//! the server answers that request with an error, as for any command it does not have, and the connection goes on. Everything else passes as it is, and so does all that
//! the server says. It reads the 20 bytes of the head of a packet and, in a command, the 5 that give its number.

/// The head of a packet: length, channel, offset (two words) and flags, big endian.
const HEAD: usize = 20;
/// Where the number of a command ends: the type `L` and four bytes after the head.
const NUMBER_END: usize = HEAD + 5;
/// The channel of the commands; any other one carries sound.
const COMMANDS: u32 = u32::MAX;
/// `LOAD_MODULE` and `UNLOAD_MODULE`. They differ from `NOT_A_COMMAND` only in the last byte, the only one that is changed.
pub const REFUSED: [u32; 2] = [51, 52];
/// `TIMEOUT`, a number that PulseAudio uses only inside a program: pipewire-pulse has it in its table with nothing to run, so it answers "not supported" and, unlike for a
/// number that is not in the table, writes no line in the journal.
pub const NOT_A_COMMAND: u32 = 1;

/// The app sent a command that has no number where the protocol has it. Its connection ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

/// The place in the packets that the app sends.
#[derive(Debug, Default)]
pub struct Filter {
    start: [u8; NUMBER_END],
    /// Bytes of this packet already seen, and its size, known once the head is whole.
    at: usize,
    size: usize,
}

impl Filter {
    /// Reads the next bytes from the app and changes in them what must be changed; then they can go to the server. After an error none of them may go.
    pub fn pass(&mut self, data: &mut [u8]) -> Result<(), Malformed> {
        let mut i = 0;
        while i < data.len() {
            if self.at >= NUMBER_END {
                let n = (self.size - self.at).min(data.len() - i);
                self.at += n;
                i += n;
            } else {
                self.start[self.at] = data[i];
                self.at += 1;
                self.check(&mut data[i])?;
                i += 1;
            }
            if self.at >= HEAD && self.at == self.size {
                *self = Filter::default();
            }
        }
        Ok(())
    }

    /// One more byte of the start of a packet is there, `last`.
    fn check(&mut self, last: &mut u8) -> Result<(), Malformed> {
        let word = |at: usize| u32::from_be_bytes(std::array::from_fn(|i| self.start[at + i]));
        let command = self.at >= HEAD && word(4) == COMMANDS;
        if self.at == HEAD {
            self.size = HEAD + word(0) as usize;
            if command && self.size < NUMBER_END {
                return Err(Malformed);
            }
        } else if command && self.at == HEAD + 1 && *last != b'L' {
            return Err(Malformed);
        } else if command && self.at == NUMBER_END && REFUSED.contains(&word(HEAD + 1)) {
            *last = NOT_A_COMMAND as u8;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(channel: u32, body: &[u8]) -> Vec<u8> {
        let mut p = (body.len() as u32).to_be_bytes().to_vec();
        p.extend_from_slice(&channel.to_be_bytes());
        p.extend_from_slice(&[0; 12]);
        p.extend_from_slice(body);
        p
    }

    fn command(number: u32, rest: &[u8]) -> Vec<u8> {
        packet(
            COMMANDS,
            &[&b"L"[..], &number.to_be_bytes(), b"L\0\0\0\x07", rest].concat(),
        )
    }

    /// What goes to the server, with the bytes in pieces of `size`.
    fn run(bytes: &[u8], size: usize) -> Result<Vec<u8>, Malformed> {
        let (mut f, mut b) = (Filter::default(), bytes.to_vec());
        b.chunks_mut(size).try_for_each(|p| f.pass(p))?;
        Ok(b)
    }

    #[test]
    fn only_the_numbers_of_the_two_commands_change_however_the_bytes_are_cut() {
        let with = |a: u32, b: u32| {
            [
                command(8, b"cookie"),
                command(a, b"tmodule-null-sink\0t\0"),
                // Sound that looks like a command, and packets shorter than the start of one.
                packet(3, &command(51, b"")),
                packet(3, b"abc"),
                command(b, b""),
                packet(3, b""),
                command(13, b""),
            ]
            .concat()
        };
        let (all, want) = (with(51, 52), with(1, 1));
        for size in 1..=all.len() {
            assert_eq!(run(&all, size).unwrap(), want, "pieces of {size}");
        }
    }

    #[test]
    fn every_other_number_stays() {
        for n in (0..300).chain([u32::MAX, 51 << 8, 0x3300_0033, 0x0100_0034]) {
            let want = if REFUSED.contains(&n) { 1 } else { n };
            assert_eq!(run(&command(n, b""), 64).unwrap(), command(want, b""));
        }
    }

    #[test]
    fn a_command_without_its_number_ends_the_connection() {
        for body in [
            &b""[..],
            b"L\0\0\0",
            b"Z\0\0\0\x33L\0\0\0\x07",
            b"\0L\0\0\0\x33",
        ] {
            for size in [1, 7, 64] {
                assert_eq!(run(&packet(COMMANDS, body), size), Err(Malformed));
            }
        }
    }

    #[test]
    fn the_longest_length_does_not_overflow() {
        let mut p = packet(3, b"abc");
        p[..4].fill(0xff);
        assert_eq!(run(&p, 5).unwrap(), p);
    }
}
