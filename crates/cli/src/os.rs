use crate::{LIMIT, config::OpId, wire::Snapshot};
use rustix::{
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    io::Errno,
    process::{self, Pid, Signal, WaitOptions},
};
use std::{
    ffi::{CString, c_char},
    io::{self, PipeReader, Read},
    os::fd::{AsFd, AsRawFd, OwnedFd},
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
    time::{Duration, Instant},
};

pub struct Strings {
    data: Vec<CString>,
    ptrs: Vec<*mut c_char>,
}

impl Strings {
    pub fn new(data: Vec<CString>) -> Self {
        let ptrs = data
            .iter()
            .map(|c| c.as_ptr().cast_mut())
            .chain([ptr::null_mut()])
            .collect();
        Self { data, ptrs }
    }
    pub fn get(&self, i: usize) -> &[u8] {
        self.data[i].as_bytes()
    }
}

pub fn clock(seconds: bool) -> Option<String> {
    // SAFETY: localtime_r writes to a private tm for the duration of this call.
    unsafe {
        let now = libc::time(ptr::null_mut());
        let mut tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return None;
        }
        let (h, m, s) = (tm.tm_hour, tm.tm_min, tm.tm_sec);
        Some(if seconds {
            format!("{h:02}:{m:02}:{s:02}")
        } else {
            format!("{h:02}:{m:02}")
        })
    }
}

fn nonblock(fd: impl AsFd) -> io::Result<()> {
    fcntl_setfl(&fd, fcntl_getfl(&fd)? | OFlags::NONBLOCK)?;
    Ok(())
}

pub fn nonblock_stdio() -> io::Result<()> {
    nonblock(io::stdin())?;
    nonblock(io::stdout())
}

fn check(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

fn spawn(s: &Snapshot, path: &Path, argv: &Strings, out: i32) -> io::Result<Pid> {
    let exe = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: argv and envp keep their NUL-terminated strings and pointer arrays live
    // through posix_spawn. Destroy each attribute or action list only after successful init.
    unsafe {
        use libc::*;
        let mut attr = std::mem::zeroed();
        let mut actions = std::mem::zeroed();
        check(posix_spawnattr_init(&mut attr))?;
        let result = (|| {
            check(posix_spawn_file_actions_init(&mut actions))?;
            let result = (|| {
                let mut defaults = std::mem::zeroed();
                let mut mask = std::mem::zeroed();
                sigemptyset(&mut mask);
                sigemptyset(&mut defaults);
                for sig in [SIGTERM, SIGHUP, SIGPIPE] {
                    sigaddset(&mut defaults, sig);
                }
                check(posix_spawnattr_setsigdefault(&mut attr, &defaults))?;
                check(posix_spawnattr_setsigmask(&mut attr, &mask))?;
                check(posix_spawnattr_setpgroup(&mut attr, 0))?;
                check(posix_spawnattr_setflags(
                    &mut attr,
                    (POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK) as _,
                ))?;
                check(posix_spawn_file_actions_addchdir_np(
                    &mut actions,
                    s.dir.as_ptr(),
                ))?;
                check(posix_spawn_file_actions_addopen(
                    &mut actions,
                    0,
                    c"/dev/null".as_ptr(),
                    O_RDWR,
                    0,
                ))?;
                check(posix_spawn_file_actions_adddup2(&mut actions, 0, 2))?;
                check(posix_spawn_file_actions_adddup2(&mut actions, out, 1))?;
                let mut pid = 0;
                check(posix_spawn(
                    &mut pid,
                    exe.as_ptr(),
                    &actions,
                    &attr,
                    argv.ptrs.as_ptr(),
                    s.envp.ptrs.as_ptr(),
                ))?;
                Pid::from_raw(pid).ok_or_else(|| io::ErrorKind::InvalidData.into())
            })();
            posix_spawn_file_actions_destroy(&mut actions);
            result
        })();
        posix_spawnattr_destroy(&mut attr);
        result
    }
}

pub struct ChildSlot {
    pub id: OpId,
    pub deadline: Instant,
    pipe: Option<PipeReader>,
    pid: Option<Pid>,
    exited: bool,
    bytes: Vec<u8>,
}

impl ChildSlot {
    pub fn start(s: &Snapshot, id: OpId, path: &Path, argv: &Strings) -> io::Result<Self> {
        let deadline = Instant::now() + Duration::from_millis(500);
        let (reader, writer) = io::pipe()?;
        nonblock(&reader)?;
        let pid = spawn(s, path, argv, writer.as_raw_fd())?;
        Ok(Self {
            id,
            deadline,
            pipe: Some(reader),
            pid: Some(pid),
            exited: false,
            bytes: vec![],
        })
    }

    fn reap(&mut self) -> io::Result<bool> {
        let pid = self.pid.take().expect("child is reaped exactly once");
        match process::kill_process_group(pid, Signal::KILL) {
            Ok(()) | Err(Errno::SRCH) => {}
            #[cfg(target_os = "macos")]
            Err(Errno::PERM) => {}
            Err(e) => return Err(e.into()),
        }
        let (_, status) =
            rustix::io::retry_on_intr(|| process::waitpid(Some(pid), WaitOptions::empty()))?
                .ok_or_else(|| io::Error::other("waitpid returned no child"))?;
        Ok(status.exit_status() == Some(0))
    }

    pub fn progress(&mut self) -> io::Result<Option<Option<String>>> {
        let mut ok = Instant::now() < self.deadline;
        if ok && let Some(pipe) = &mut self.pipe {
            let mut buf = [0; 8192];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => {
                        self.pipe = None;
                        break;
                    }
                    Ok(n) if self.bytes.len() + n <= LIMIT => {
                        self.bytes.extend_from_slice(&buf[..n])
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
        }
        if ok && !self.exited {
            return Ok(None);
        }
        let success = self.reap()?;
        Ok(Some((success && ok).then(|| {
            String::from_utf8_lossy(&self.bytes).trim().to_owned()
        })))
    }
}

impl Drop for ChildSlot {
    fn drop(&mut self) {
        if self.pid.is_some()
            && let Err(e) = self.reap()
        {
            eprintln!("capsule: wait: {e}")
        }
    }
}

pub type Children = [Option<ChildSlot>; 4];

pub struct Events(OwnedFd);

impl Events {
    pub fn open() -> io::Result<Self> {
        process::setpgid(None, None)?;
        nonblock_stdio()?;
        #[cfg(target_os = "macos")]
        // SAFETY: install the system ignore disposition before registering kqueue filters.
        unsafe {
            let queue = rustix::event::kqueue::kqueue()?;
            for sig in [libc::SIGTERM, libc::SIGHUP] {
                if libc::signal(sig, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(Self(queue))
        }
        #[cfg(target_os = "linux")]
        // SAFETY: initialize the mask before use and transfer the fresh signalfd exactly once.
        unsafe {
            use std::os::fd::FromRawFd;
            let mut mask = std::mem::zeroed();
            libc::sigemptyset(&mut mask);
            for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGCHLD] {
                libc::sigaddset(&mut mask, sig);
            }
            if libc::sigprocmask(libc::SIG_BLOCK, &mask, ptr::null_mut()) < 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = libc::signalfd(-1, &mask, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(OwnedFd::from_raw_fd(fd)))
        }
    }

    #[cfg(target_os = "macos")]
    pub fn wait(
        &self,
        children: &mut Children,
        readable: bool,
        writable: bool,
        timeout: Option<Duration>,
    ) -> io::Result<bool> {
        use libc::*;
        let mut changes = Vec::with_capacity(12);
        let mut add = |ident, filter, fflags| {
            changes.push(kevent {
                ident,
                filter,
                flags: EV_ADD | EV_ONESHOT,
                fflags,
                data: 0,
                udata: ptr::null_mut(),
            })
        };
        if readable {
            add(0, EVFILT_READ, 0);
        }
        if writable {
            add(1, EVFILT_WRITE, 0)
        }
        add(SIGTERM as _, EVFILT_SIGNAL, 0);
        add(SIGHUP as _, EVFILT_SIGNAL, 0);
        for c in children.iter().flatten() {
            if let Some(pipe) = &c.pipe {
                add(pipe.as_raw_fd() as _, EVFILT_READ, 0)
            }
            add(
                c.pid.expect("active child").as_raw_pid() as _,
                EVFILT_PROC,
                NOTE_EXIT,
            );
        }
        let ts = timeout.map(|d| timespec {
            tv_sec: d.as_secs() as _,
            tv_nsec: d.subsec_nanos() as _,
        });
        let mut events = [changes[0]; 12];
        // SAFETY: the arrays and optional timeout remain live with the supplied element counts.
        let n = unsafe {
            kevent(
                self.0.as_raw_fd(),
                changes.as_ptr(),
                changes.len() as _,
                events.as_mut_ptr(),
                events.len() as _,
                ts.as_ref().map_or(ptr::null(), ptr::from_ref),
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        for e in &events[..n as usize] {
            if e.flags & EV_ERROR != 0 && !(e.filter == EVFILT_PROC && e.data == ESRCH as _) {
                return Err(io::Error::from_raw_os_error(e.data as i32));
            }
            if e.filter == EVFILT_SIGNAL {
                return Ok(false);
            }
            if e.filter == EVFILT_PROC {
                for c in children.iter_mut().flatten() {
                    if c.pid.expect("active child").as_raw_pid() == e.ident as i32 {
                        c.exited = true
                    }
                }
            }
        }
        Ok(true)
    }

    #[cfg(target_os = "linux")]
    pub fn wait(
        &self,
        children: &mut Children,
        readable: bool,
        writable: bool,
        timeout: Option<Duration>,
    ) -> io::Result<bool> {
        use rustix::{
            event::{PollFd, PollFlags, poll},
            process::{WaitId, WaitIdOptions as W, waitid},
        };
        let (input, output) = (io::stdin(), io::stdout());
        let mut fds = vec![PollFd::new(&self.0, PollFlags::IN)];
        if readable {
            fds.push(PollFd::new(&input, PollFlags::IN))
        }
        if writable {
            fds.push(PollFd::new(&output, PollFlags::OUT))
        }
        for pipe in children.iter().flatten().filter_map(|c| c.pipe.as_ref()) {
            fds.push(PollFd::new(pipe, PollFlags::IN));
        }
        poll(
            &mut fds,
            timeout
                .map(|d| d.try_into().expect("timeout is at most two seconds"))
                .as_ref(),
        )?;
        if !fds[0].revents().is_empty() {
            let mut buf = [0u8; 128];
            if rustix::io::read(&self.0, &mut buf[..])? != buf.len() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if buf[..4] != (libc::SIGCHLD as u32).to_ne_bytes() {
                return Ok(false);
            }
        }
        for c in children.iter_mut().flatten() {
            c.exited = waitid(
                WaitId::Pid(c.pid.expect("active child")),
                W::NOHANG | W::NOWAIT | W::EXITED,
            )?
            .is_some()
        }
        Ok(true)
    }
}
