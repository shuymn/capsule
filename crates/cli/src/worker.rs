use crate::{
    LIMIT,
    config::{Config, State},
    context::{Context, Git, Head},
    os::{ChildSlot, Children, Events},
    render::render,
    wire::{self, Local, Request, Snapshot},
};
use rustix::io::{self as fd, Errno};
use std::{
    io,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Worker {
    config: Config,
    snapshot: Option<Snapshot>,
    snap_id: u64,
    local: Local,
    ctx: Context,
    git: Git,
    modules: Vec<Option<String>>,
    settled: Option<Head>,
    children: Children,
    deadline: Option<Instant>,
    out: Vec<u8>,
}

impl Worker {
    fn respond(&mut self) -> io::Result<()> {
        let lines = render(
            &self.config.plan,
            &self.ctx,
            &self.local,
            &self.git,
            &self.modules,
        );
        wire::respond(
            &mut self.out,
            self.local.gen_id,
            lines,
            self.deadline.is_none(),
        )
    }

    fn commit(&mut self) -> io::Result<()> {
        let p = &self.config.plan;
        let status = match &p.ops[0].state {
            State::Done(value) if self.ctx.head.root.is_some() => value.as_deref(),
            _ => None,
        };
        self.git = Git::new(self.ctx.head.clone(), status);
        self.modules = p.observations();
        self.settled = Some(self.git.head.clone());
        self.deadline = None;
        self.respond()
    }

    fn request(&mut self, r: Request) -> io::Result<()> {
        let (local, id, new) = match r {
            Request::Redraw(id, cols, vicmd) => {
                if id != self.local.gen_id || self.snapshot.is_none() {
                    return Ok(());
                }
                self.local.cols = cols;
                self.local.vicmd = vicmd;
                return self.respond();
            }
            Request::Start(l, id, s) => (l, id, s),
        };
        if local.gen_id <= self.local.gen_id && self.snapshot.is_some() {
            return Ok(());
        }
        if let Some(s) = new {
            self.snapshot = Some(s);
            self.snap_id = id;
            self.settled = None;
        }
        let Some(s) = &self.snapshot else {
            return Ok(());
        };
        if id != self.snap_id {
            return Ok(());
        }
        self.children = Default::default();
        self.local = local;
        self.deadline = Some(Instant::now() + Duration::from_secs(2));
        if self.config.reload(s) {
            self.settled = None
        }
        let p = &mut self.config.plan;
        self.ctx = Context::scan(s, !p.git.disabled);
        p.begin(s, self.ctx.head.root.is_some());
        if !p.ops.iter().any(|op| matches!(op.state, State::Queued(_))) {
            return self.commit();
        }
        if self.settled.as_ref() != Some(&self.ctx.head) {
            self.settled = None;
            self.git = Git::new(self.ctx.head.clone(), None);
            self.modules = p.observations();
        }
        self.respond()
    }

    fn drive(&mut self) -> io::Result<()> {
        let Some(end) = self.deadline else {
            return Ok(());
        };
        if Instant::now() >= end {
            self.children = Default::default();
            return self.commit();
        }
        let s = self
            .snapshot
            .as_ref()
            .expect("active generation has a snapshot");
        let p = &mut self.config.plan;
        for slot in &mut self.children {
            if let Some(child) = slot
                && let Some(result) = child.progress()?
            {
                assert!(matches!(p.ops[child.id].state, State::Running));
                p.ops[child.id].state = State::Done(result);
                *slot = None;
                p.advance(s);
            }
        }
        while let Some(slot) = self.children.iter_mut().find(|c| c.is_none()) {
            if Instant::now() >= end {
                break;
            }
            let Some((id, op, path)) =
                p.ops
                    .iter()
                    .enumerate()
                    .find_map(|(id, op)| match &op.state {
                        State::Queued(path) => Some((id, op, path)),
                        _ => None,
                    })
            else {
                break;
            };
            match ChildSlot::start(s, id, path, &op.argv) {
                Ok(child) => {
                    *slot = Some(child);
                    p.ops[id].state = State::Running
                }
                Err(_) => {
                    p.ops[id].state = State::Done(None);
                    p.advance(s)
                }
            }
        }
        if Instant::now() >= end || self.children.iter().all(Option::is_none) {
            self.children = Default::default();
            self.commit()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        while !self.out.is_empty() {
            match fd::write(io::stdout(), &self.out) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => {
                    self.out.drain(..n);
                }
                Err(Errno::AGAIN) => break,
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    fn run(&mut self, events: Events) -> io::Result<()> {
        let mut input = Vec::new();
        let mut buf = [0; LIMIT];
        loop {
            let mut used = 0;
            while self.out.len() < LIMIT
                && let Some((request, len)) = wire::decode(&input[used..])?
            {
                self.request(request)?;
                used += len;
            }
            input.drain(..used);
            let paused = !input.is_empty() && self.out.len() >= LIMIT;
            self.flush()?;
            self.drive()?;
            self.flush()?;
            let readable = self.out.len() < LIMIT;
            if paused && readable {
                continue;
            }
            let timeout = self
                .children
                .iter()
                .flatten()
                .map(|c| c.deadline)
                .chain(self.deadline)
                .min()
                .map(|t| t.saturating_duration_since(Instant::now()));
            match events.wait(&mut self.children, readable, !self.out.is_empty(), timeout) {
                Ok(false) => return Ok(()),
                Ok(true) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
            if !readable {
                continue;
            }
            match fd::read(io::stdin(), &mut buf[..]) {
                Ok(0) if input.is_empty() => return Ok(()),
                Ok(0) => return Err(io::ErrorKind::InvalidData.into()),
                Ok(n) => {
                    input.extend_from_slice(&buf[..n]);
                    self.out.extend_from_slice(b"K\n");
                }
                Err(Errno::AGAIN | Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
}

pub fn run() -> io::Result<()> {
    Worker::default().run(Events::open()?)
}
