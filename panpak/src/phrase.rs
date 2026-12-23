// SPDX-License-Identifier: MIT OR Apache-2.0
//! The 24 words of the recovery key, asked at the terminal (`pack --recover`). They are read from the terminal itself, never from the command line (it stays in the history of
//! the shell, and every program of the person can read it) nor from the standard input; they are not shown while they are typed, and no message ever repeats one, right or wrong:
//! what a command prints ends in logs. A word that is not in the list is asked again at once, by its number.
use anyhow::{Context, Result};
use panpak_core::{coded, ErrorCode};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicPtr, Ordering};

const COUNT: usize = 24;
/// How many times the whole phrase is asked when it does not check.
const TRIES: usize = 3;

/// The words that were given so far.
#[derive(Default)]
struct Given(Vec<String>);

impl Given {
    /// The words of a line, in order. `Err`: the number of the first word that is not in the list, or is one too many; the ones before it are kept, the rest is dropped.
    fn add(&mut self, line: &str) -> std::result::Result<(), usize> {
        for w in line.split_whitespace() {
            let w = w.to_ascii_lowercase();
            if self.0.len() == COUNT || !panpak_core::trust::is_phrase_word(&w) {
                return Err(self.0.len() + 1);
            }
            self.0.push(w);
        }
        Ok(())
    }
}

/// The signals from outside that end the command (the keyboard sends none while the words are asked): the terminal is put back first. After any other signal that
/// ends it, such as SIGKILL, the terminal stays without echo (`stty sane` puts it back).
const ENDING: [libc::c_int; 4] = [libc::SIGTERM, libc::SIGINT, libc::SIGQUIT, libc::SIGHUP];

/// The terminal and its state before, for `put_back`. Never freed: a signal may be reading it.
static BEFORE: AtomicPtr<(libc::c_int, libc::termios)> = AtomicPtr::new(std::ptr::null_mut());

/// The handler of `ENDING`. SA_RESETHAND has put the default action back, so the signal raised here ends the command when the handler returns.
extern "C" fn put_back(signal: libc::c_int) {
    let p = BEFORE.load(Ordering::SeqCst);
    // Only from the foreground: from the background tcsetattr would stop the command, or change the terminal under the program that has it now.
    // SAFETY: these functions may be called in a handler (signal-safety(7)); `p` is null or a value that is never freed.
    unsafe {
        if let Some((fd, before)) = p.as_ref() {
            if libc::tcgetpgrp(*fd) == libc::getpgrp() {
                libc::tcsetattr(*fd, libc::TCSANOW, before);
            }
        }
        libc::raise(signal);
    }
}

/// The terminal without echo; as it was before, when this goes away or a signal of `ENDING` comes.
struct Quiet<'a> {
    tty: &'a std::fs::File,
    before: libc::termios,
    quiet: libc::termios,
    actions: Vec<(libc::c_int, libc::sigaction)>,
}

impl<'a> Quiet<'a> {
    fn new(tty: &'a std::fs::File) -> std::io::Result<Quiet<'a>> {
        // SAFETY: tcgetattr on an open terminal fills in the termios; sigaction gets a handler that only calls what a handler may call.
        let mut q = unsafe {
            let mut before: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(tty.as_raw_fd(), &mut before) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut quiet = before;
            // No signal from the keyboard: Ctrl+C ends the line instead (VEOL), and the command says that it stopped.
            quiet.c_lflag &= !(libc::ECHO | libc::ECHOE | libc::ECHOK | libc::ECHONL | libc::ISIG);
            quiet.c_cc[libc::VEOL] = CTRL_C;
            Quiet {
                tty,
                before,
                quiet,
                actions: Vec::new(),
            }
        };
        BEFORE.store(
            Box::into_raw(Box::new((tty.as_raw_fd(), q.before))),
            Ordering::SeqCst,
        );
        for signal in ENDING {
            // SAFETY: as above. A signal that the caller had ignored (nohup) stays ignored.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(signal, std::ptr::null(), &mut old);
                if old.sa_sigaction == libc::SIG_IGN {
                    continue;
                }
                let mut new: libc::sigaction = std::mem::zeroed();
                new.sa_sigaction = put_back as extern "C" fn(libc::c_int) as libc::sighandler_t;
                new.sa_flags = libc::SA_RESETHAND;
                libc::sigaction(signal, &new, std::ptr::null_mut());
                q.actions.push((signal, old));
            }
        }
        // What was typed before this was shown: it is dropped.
        q.set(libc::TCSAFLUSH)?;
        Ok(q)
    }

    /// Without echo from now on. Again before each line: a shell may have put the echo back while the command was stopped from outside.
    fn set(&self, when: libc::c_int) -> std::io::Result<()> {
        // SAFETY: an open terminal, and a termios that tcgetattr filled in.
        if unsafe { libc::tcsetattr(self.tty.as_raw_fd(), when, &self.quiet) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Quiet<'_> {
    fn drop(&mut self) {
        // SAFETY: as above; TCSAFLUSH drops what was typed and not read, so the rest of a phrase does not reach the shell.
        unsafe {
            libc::tcsetattr(self.tty.as_raw_fd(), libc::TCSAFLUSH, &self.before);
            for (signal, old) in &self.actions {
                libc::sigaction(*signal, old, std::ptr::null_mut());
            }
        }
        BEFORE.store(std::ptr::null_mut(), Ordering::SeqCst);
    }
}

const CTRL_C: u8 = 3;

/// The secret of the recovery key, from the 24 words that the person types.
pub fn ask() -> Result<[u8; 32]> {
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .map_err(|_| {
            coded(
                ErrorCode::E5004,
                "--recover asks for the 24 words at a terminal, and there is none here: run the command in a terminal",
            )
        })?;
    // From here on the secret is in this process: no core file, and no other program of the person can read its memory.
    // SAFETY: prctl with plain numbers.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error())
            .context("the words cannot be kept from other programs");
    }
    let quiet = Quiet::new(&tty).context("the terminal cannot hide what is typed")?;
    let say = |t: &str| (&tty).write_all(t.as_bytes());
    say("Recovery phrase: type the 24 words, each followed by Enter. They are not shown. Ctrl+C stops.\n")?;
    let mut tries = 0;
    loop {
        let mut given = Given::default();
        while given.0.len() < COUNT {
            say(&format!("Word {} of {COUNT}: ", given.0.len() + 1))?;
            quiet
                .set(libc::TCSANOW)
                .context("the terminal cannot hide what is typed")?;
            let line = read_line(&tty)?;
            say("\n")?;
            let line =
                line.ok_or_else(|| coded(ErrorCode::E1003, "stopped: nothing was signed"))?;
            if let Err(n) = given.add(&line) {
                say(&if n > COUNT {
                    format!("There are more than {COUNT} words: the rest was dropped.\n")
                } else {
                    format!("Word {n} is not in the list of the recovery words. Type it again.\n")
                })?;
            }
        }
        tries += 1;
        match panpak_core::trust::secret_of(&given.0.join(" ")) {
            Ok(s) => {
                drop(quiet);
                return Ok(s);
            }
            Err(e) if tries == TRIES => return Err(e),
            Err(_) => say(
                "The 24 words do not go together: one is wrong or out of place. Type them all again.\n",
            )?,
        }
    }
}

/// A line of the terminal; `None` on Ctrl+C or Ctrl+D.
fn read_line(mut tty: &std::fs::File) -> Result<Option<String>> {
    let mut line = Vec::new();
    let mut b = [0u8; 256];
    loop {
        let n = match tty.read(&mut b) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("read the terminal"),
        };
        if n == 0 || b[..n].contains(&CTRL_C) {
            return Ok(None);
        }
        line.extend_from_slice(&b[..n]);
        if line.ends_with(b"\n") {
            return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
        }
        if line.len() > 8192 {
            anyhow::bail!("a line of the terminal is too long");
        }
    }
}

/// The refusal when words of a recovery phrase are on the command line, also with some of them mistyped: the message never repeats them.
pub fn refuse_words(args: &[String]) -> Result<()> {
    let is_word = |a: &str| panpak_core::trust::is_phrase_word(&a.to_ascii_lowercase());
    // In one argument: twelve words of the list, and three of four are; a sentence has far fewer. The name of a file (`open`) is not a phrase.
    let phrase = |a: &String| {
        // Twelve words of three letters or more, and what is between them: every other argument is told without reading the list.
        if a.len() < 12 * 3 + 11 {
            return false;
        }
        let (mut all, mut good) = (0, 0);
        for w in a
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|w| !w.is_empty())
        {
            all += 1;
            good += usize::from(is_word(w));
        }
        good >= 12 && good * 4 >= all * 3 && !std::path::Path::new(a).exists()
    };
    let row = args.windows(12).any(|w| w.iter().all(|a| is_word(a))) || args.iter().any(phrase);
    // After an option of the recovery one word is enough, unless a file has that name; `--recover=...` is no form of the option, and what follows may be words.
    let after = args.windows(2).any(|w| {
        ["--recover", "--recover-with"].contains(&w[0].as_str())
            && w[1].split_whitespace().next().is_some_and(is_word)
            && !std::path::Path::new(&w[1]).exists()
    }) || args
        .iter()
        .any(|a| a.starts_with("--recover=") || a.starts_with("--recover-with="));
    if row || after {
        return Err(coded(
            ErrorCode::E5001,
            "the words of a recovery phrase are never given on the command line: they stay in the history of the shell (clean it now), and other programs can read them. Use `panpak pack ... --recover`, which asks for them without showing them",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_taken_one_by_one_or_many_and_a_wrong_one_is_told_by_its_number() {
        let mut g = Given::default();
        g.add("abandon\n").unwrap();
        g.add("  Ability able \n").unwrap();
        assert_eq!(g.0, ["abandon", "ability", "able"]);
        assert_eq!(g.add("about xxxx above\n"), Err(5));
        assert_eq!(
            g.0.len(),
            4,
            "the one before the wrong one is kept, the ones after are not"
        );
        g.add("\n").unwrap();
        for _ in 4..24 {
            g.add("abandon").unwrap();
        }
        assert_eq!(g.add("abandon"), Err(25));
        assert_eq!(g.0.len(), 24);
    }

    #[test]
    fn a_phrase_on_the_command_line_is_refused_without_repeating_it() {
        let a = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let twelve = "legal winner thank year wave sausage worth useful legal winner thank yellow";
        for bad in [
            a(&format!("panpak pack dir --recover {twelve}")),
            a(&format!("panpak {twelve}")),
            a("panpak pack dir --recover legal"),
            a("panpak pack dir --recover-with legal winner"),
            vec![
                "panpak".into(),
                "pack".into(),
                "--recover-with".into(),
                twelve.into(),
            ],
            // One word mistyped, and forms that are not options.
            vec![
                "panpak".into(),
                "--recover-with".into(),
                format!("{twelve} abandn able"),
            ],
            vec![
                "panpak".into(),
                "pack".into(),
                format!("{twelve} abandn able"),
            ],
            vec!["panpak".into(), format!("--recover={twelve}")],
            a("panpak pack dir --recover=legal"),
            a("panpak pack dir --recover-with=legal"),
        ] {
            let e = format!("{:#}", refuse_words(&bad).unwrap_err());
            for w in twelve.split(' ').filter(|w| *w != "year") {
                assert!(
                    !e.split(|c: char| !c.is_alphanumeric()).any(|x| x == w),
                    "{w}: {e}"
                );
            }
        }
        for good in [
            a("panpak install update remove open list"),
            a("panpak pack dir --recover --stub s"),
            a("panpak pack dir --recover-with /tmp/words"),
            // A sentence, as the reason of `start-failed`, is not a phrase.
            vec![
                "panpak".into(),
                "The app can not start: the system has no room left for one more file, and the app must write there before it can open a window; try again after you have made some room, or ask the author for help with this error.".into(),
            ],
        ] {
            refuse_words(&good).unwrap();
        }
    }
}
