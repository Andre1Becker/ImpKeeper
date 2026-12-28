//! A child of the binary on a pseudo-terminal.

#![allow(dead_code)]

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::Path;
use std::process::{Child, Command, Stdio};

const BINARY: &str = env!("CARGO_BIN_EXE_impkeeper");

pub struct Session {
    pub child: Child,
    pub master: File,
    slave: File,
    seen: String,
    read: usize,
}

impl Session {
    pub fn start(dir: &Path, args: &[&str]) -> Self {
        Self::start_with_env(dir, args, &[], &[])
    }

    /// Like [`start`], with extra environment variables set and others removed.
    pub fn start_with_env(
        dir: &Path,
        args: &[&str],
        envs: &[(&str, &str)],
        removed: &[&str],
    ) -> Self {
        let (mut master, mut slave) = (-1, -1);
        // SAFETY: both descriptors are writable; the other arguments are optional.
        let opened = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert_eq!(opened, 0, "openpty");
        // SAFETY: openpty returned two descriptors that nothing else owns.
        let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
        let mut command = Command::new(BINARY);
        command
            .current_dir(dir)
            .args(args)
            .stdin(slave.try_clone().expect("stdin"))
            .stderr(slave.try_clone().expect("stderr"))
            .stdout(Stdio::piped());
        for (name, value) in envs {
            command.env(name, value);
        }
        for name in removed {
            command.env_remove(name);
        }
        let child = command.spawn().expect("spawn");
        Self {
            child,
            master,
            slave,
            seen: String::new(),
            read: 0,
        }
    }

    /// Waits until the terminal shows `text` after the previous match.
    pub fn expect(&mut self, text: &str) {
        loop {
            if let Some(found) = self.seen[self.read..].find(text) {
                self.read += found + text.len();
                return;
            }
            let mut ready = libc::pollfd {
                fd: self.master.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid pollfd.
            let polled = unsafe { libc::poll(&mut ready, 1, 30_000) };
            assert_eq!(polled, 1, "no {text:?} in {:?}", self.seen);
            let mut buffer = [0; 4096];
            let n = self.master.read(&mut buffer).expect("terminal");
            self.seen.push_str(&String::from_utf8_lossy(&buffer[..n]));
        }
    }

    pub fn answer(&mut self, prompt: &str, text: &str) {
        self.expect(prompt);
        writeln!(self.master, "{text}").expect("answer");
    }

    pub fn echoes(&self) -> bool {
        // SAFETY: a zeroed termios is a valid output buffer.
        let mut settings: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: the slave descriptor is open.
        let read = unsafe { libc::tcgetattr(self.slave.as_raw_fd(), &mut settings) };
        assert_eq!(read, 0);
        settings.c_lflag & libc::ECHO != 0
    }

    /// The exit status, standard output and everything shown.
    pub fn finish(mut self, last: &str) -> (bool, String, String) {
        self.expect(last);
        let output = self.child.wait_with_output().expect("wait");
        let stdout = String::from_utf8(output.stdout).expect("stdout");
        (output.status.success(), stdout, self.seen)
    }
}
