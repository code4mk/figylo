//! Running commands, in the foreground and out of it.
//!
//! A trait, because the tools must be testable without spawning processes,
//! and because the editor panel is deliberately not given one — a tool whose
//! context has no shell says so and stops, which is a narrower tool set
//! enforced by construction rather than by remembering.
//!
//! ## Three things here are not obvious and all three are bugs if missed
//!
//! **Output is read while the process runs, not after it.** A pipe has a
//! buffer of a few dozen kilobytes; a command that fills it blocks forever
//! writing, while the parent blocks forever waiting for it to exit. A
//! `cargo build` with warnings hits this within a second. So each stream
//! gets a reader thread from the moment of spawn.
//!
//! **A timeout kills.** Returning "timed out" while leaving the process
//! running is how an agent accumulates eleven dev servers in an afternoon.
//!
//! **A background command is killed when the session goes.** The registry
//! owns the children; dropping it takes them with it.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::spawn;

/// Stops a command **and everything it started**.
///
/// `Child::kill` stops one process, and almost nothing worth running in
/// the background is one process. `pnpm -s dev` is `sh` → `pnpm` →
/// `next` → a worker per core; killing the `sh` leaves the dev server
/// holding its port, with the row that started it gone from the window
/// and nothing left to stop it by. The Stop button looked broken
/// because the thing it stopped was not the thing anybody meant.
///
/// On POSIX the child is a group leader — see `SystemShell::spawn` —
/// so the group id is the child's own pid and one `killpg` reaches the
/// whole tree. Politely first: `SIGTERM`, a moment to let a dev server
/// close its sockets and its watchers, then `SIGKILL` for whatever is
/// left. A quarter of a second is not a graceful-shutdown budget and is
/// not meant to be; it is long enough for a signal handler to run and
/// short enough that nobody waits on the button.
///
/// On Windows the tree is `taskkill /T`, which is what a process with
/// no job object has. The language servers use a real job object (see
/// `lsp/job.rs`) because they are started once and held; these are
/// started by the model, at any rate, and `taskkill` needs nothing kept
/// alive to work.
///
/// `Child::kill` still runs at the end on both: the group may already
/// be gone, and `wait` is what reaps it rather than leaving a zombie
/// for the waiter thread to find.
fn stop_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as i32;
        // SAFETY: `killpg` takes a group id and a signal and returns an
        // error for a group that is gone, which is the ordinary case
        // for a command that has already finished.
        unsafe {
            libc::killpg(pid, libc::SIGTERM);
        }
        for _ in 0..25 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }

    #[cfg(windows)]
    {
        let _ = spawn::command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    let _ = child.kill();
    let _ = child.wait();
}

/// How often [`Shell::wait`] looks at the output buffer.
///
/// The buffer is a `Vec` behind a mutex in this process, so a look
/// costs nanoseconds — this is about how soon a line reaches the
/// screen, not about load.
const POLL_EVERY: Duration = Duration::from_millis(250);

/// What a finished command produced.
#[derive(Debug, Clone)]
pub struct Finished {
    /// Interleaved, in the order the two streams were written, because that
    /// is how the command meant it to be read: a compiler's errors belong
    /// between the lines of progress they interrupted.
    pub output: Vec<String>,
    pub status: i32,
    pub timed_out: bool,
    pub ms: u64,
}

/// How a watched command ended: on its own, or by being let go.
#[derive(Debug, Clone)]
pub enum Watched {
    /// It finished, failed or timed out — the ordinary ending.
    Done(Finished),
    /// Somebody moved it to the background while it ran. **It is still
    /// running**, under this id, and nothing has been waited for.
    Moved { id: String, lines: usize },
}

/// One background job, as the window reports it.
///
/// Includes jobs that have **finished**, which is the difference from
/// [`Shell::running`]. The window needs both: the running ones to say
/// what is happening, and the newly finished ones to say what
/// happened. A job that vanished from a list is not an outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobState {
    pub id: String,
    pub command: String,
    /// Which conversation started it — see [`Shell::start`].
    pub owner: String,
    pub finished: bool,
    pub status: Option<i32>,
    /// How long it has been going, or how long it took.
    pub ms: u64,
    /// How much it has written, so the window can say "nothing yet".
    pub lines: usize,
}

/// What a command that is still going has said so far.
#[derive(Debug, Clone)]
pub struct Running {
    pub id: String,
    pub lines: Vec<String>,
    /// How many lines exist in total, so the caller can ask for the rest.
    pub total: usize,
    pub finished: bool,
    pub status: Option<i32>,
}

pub trait Shell: Send + Sync {
    /// Runs to completion, or to the timeout, whichever comes first.
    fn run(&self, command: &str, cwd: &Path, timeout: Duration) -> Result<Finished, String>;

    /// The same, reporting each line as it arrives.
    ///
    /// A default that calls [`Shell::run`] and says nothing until the
    /// end, so a shell that cannot stream — a test's, mostly — is
    /// still a shell. The real one overrides it: the wait loop is
    /// already polling every fifteen milliseconds, and the lines are
    /// already accumulating in a shared buffer, so watching them is a
    /// cursor and not a second mechanism.
    fn watch(
        &self,
        command: &str,
        cwd: &Path,
        timeout: Duration,
        _owner: &str,
        _on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<Watched, String> {
        self.run(command, cwd, timeout).map(Watched::Done)
    }

    /// Let go of what `owner` is running now, leaving it running.
    ///
    /// The person watching a command decides it is going to take a
    /// while and would rather have the agent back. The alternatives
    /// without this are both bad: wait, or kill it and lose the work
    /// it has already done.
    ///
    /// Returns the id it will be found under. The id is minted here,
    /// not by the wait loop, because the keypress is owed an answer
    /// immediately and the loop notices on its next tick.
    ///
    /// Default: not supported, which is the honest answer for a shell
    /// that does not run anything in the background either.
    fn detach(&self, _owner: &str) -> Result<String, String> {
        Err("this shell cannot move a command to the background".into())
    }
    /// Starts something that keeps going, and returns its id.
    ///
    /// `owner` is which conversation started it — `"window"` or
    /// `"panel"`. The shell is one per window and both surfaces share
    /// it, which is right: it is one machine and one set of processes,
    /// and a build that vanished because you looked at it from the
    /// other panel would be a worse lie than a shared list.
    ///
    /// But *reporting* a finished job is not sharing. Both surfaces
    /// watch the same list, so without this both would tell their own
    /// model that the build finished — two conversations each spending
    /// a request on it, one of which never started it and has no idea
    /// what it was for.
    fn start(&self, command: &str, cwd: &Path, owner: &str) -> Result<String, String>;
    /// Lines from `from` onwards.
    fn poll(&self, id: &str, from: usize) -> Result<Running, String>;

    /// Blocks until the job ends, or the deadline passes.
    ///
    /// This exists because of what a model does without it. Asked to
    /// build a Docker image in the background and report back, it has
    /// only `poll` — so it calls it, gets "still running, 7 lines",
    /// and calls it again. Each of those is a whole round trip:
    /// request, tool call, result, request. A four-minute build
    /// becomes forty of them, the transcript becomes forty rows that
    /// each say nothing, and the session pays for its entire history
    /// forty times over to learn the same fact.
    ///
    /// Waiting is the backend's job. It has the process handle, it is
    /// already polling the buffer every fifteen milliseconds, and it
    /// can block a thread for four minutes for nothing. One tool call
    /// in, one answer out.
    ///
    /// `on_line` is called with each new line as it arrives, so a wait
    /// that takes four minutes is something to read rather than a
    /// spinner — the turn loop wires it to the row's progress.
    ///
    /// A default over `poll`, so a shell that only knows how to poll
    /// still knows how to wait.
    fn wait(
        &self,
        id: &str,
        from: usize,
        deadline: Duration,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<Running, String> {
        let started = Instant::now();
        let mut cursor = from;
        let mut seen: Vec<String> = Vec::new();

        loop {
            let mut running = self.poll(id, cursor)?;
            for line in &running.lines {
                on_line(line);
            }
            cursor = running.total;
            seen.append(&mut running.lines);

            /*
              Finished, or out of time. Both return the same shape and
              the caller tells them apart by `finished` — a wait that
              timed out has not failed, it has not finished, and those
              are different sentences to put in front of a model.
            */
            if running.finished || started.elapsed() >= deadline {
                running.lines = seen;
                return Ok(running);
            }

            /*
              A quarter of a second.

              The buffer is a `Vec` behind a mutex in this process, so
              a poll is nanoseconds — the interval is about how soon a
              line should reach the screen, not about load. Much
              longer and the output arrives in visible clumps; much
              shorter and it is a spin loop for no gain.
            */
            std::thread::sleep(POLL_EVERY);
        }
    }

    fn kill(&self, id: &str) -> Result<(), String>;
    /// What is still running, for the window's background chip.
    fn running(&self) -> Vec<(String, String)>;

    /// Every job this shell knows about, running or finished.
    ///
    /// The window polls this — which is the opposite of the advice
    /// `bash_wait` exists to enforce, and for a reason worth writing
    /// down. A *model* polling costs a request that re-sends the whole
    /// conversation; the window polling costs a lock and a `Vec`
    /// clone. The expensive loop is the one with a language model in
    /// it.
    ///
    /// A default over `running`, so a shell that only tracks live jobs
    /// still answers — it simply never reports a finished one.
    fn jobs(&self) -> Vec<JobState> {
        self.running()
            .into_iter()
            .map(|(id, command)| JobState {
                id,
                command,
                owner: String::new(),
                finished: false,
                status: None,
                ms: 0,
                lines: 0,
            })
            .collect()
    }
}

/* ─── The real one ───────────────────────────────────────────────────────── */

#[derive(Default)]
pub struct SystemShell {
    jobs: Mutex<HashMap<String, Job>>,
    next: AtomicU64,
    /// Owners who have asked for their running command to be moved to
    /// the background, each holding the id it will get.
    ///
    /// The id is minted by [`Shell::detach`] rather than by the wait
    /// loop that uses it, because the person who pressed the key is
    /// owed an answer now — "moved to bg_3" — and the loop may be up
    /// to fifteen milliseconds from noticing. One id, allocated once,
    /// told to both.
    detaching: Mutex<HashMap<String, String>>,
}

struct Job {
    command: String,
    owner: String,
    child: Arc<Mutex<Child>>,
    lines: Arc<Mutex<Vec<String>>>,
    done: Arc<AtomicBool>,
    status: Arc<Mutex<Option<i32>>>,
    /// When it was started, so the window can say how long a build has
    /// been going without keeping its own clock per job.
    started: Instant,
}

impl SystemShell {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether this owner has asked to let go of what it is running.
    ///
    /// Takes the request as it reads it: a detach is for the command
    /// that was running when the key was pressed, and leaving the
    /// flag set would move the *next* command too.
    fn wanted_detached(&self, owner: &str) -> Option<String> {
        if owner.is_empty() {
            return None;
        }
        self.detaching.lock().ok()?.remove(owner)
    }

    /// Takes a command that is already running into the background.
    ///
    /// The same `Job` a `start` would have made, from a child that is
    /// mid-flight. The one difference is `started`: it is set to now,
    /// which slightly understates how long the thing has been going.
    /// The alternative is threading the original instant through, and
    /// a clock that is a few seconds generous on a job somebody has
    /// been watching anyway is not worth the plumbing.
    fn adopt(
        &self,
        id: String,
        command: &str,
        owner: &str,
        child: Child,
        lines: Arc<Mutex<Vec<String>>>,
    ) -> Result<(), String> {
        let child = Arc::new(Mutex::new(child));
        let done = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(None));

        // The same waiter a `start` gets, for the same reason: without
        // it a job nobody polls stays a zombie until the session ends.
        {
            let child = Arc::clone(&child);
            let done = Arc::clone(&done);
            let status = Arc::clone(&status);
            std::thread::spawn(move || loop {
                let finished = child.lock().ok().and_then(|mut c| c.try_wait().ok().flatten());
                if let Some(code) = finished {
                    if let Ok(mut status) = status.lock() {
                        *status = Some(code.code().unwrap_or(-1));
                    }
                    done.store(true, Ordering::SeqCst);
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            });
        }

        self.jobs.lock().map_err(|e| e.to_string())?.insert(
            id,
            Job {
                command: command.to_string(),
                owner: owner.to_string(),
                child,
                lines,
                done,
                status,
                started: Instant::now(),
            },
        );
        Ok(())
    }

    /// `sh -c` on POSIX, `cmd /C` on Windows.
    ///
    /// The user's login shell is deliberately not used. A command the model
    /// wrote should behave the same on every machine, and somebody's `zsh`
    /// with forty plugins and a `cd` override is not a stable interpreter —
    /// it is also seconds of startup on every call.
    fn spawn(command: &str, cwd: &Path) -> Result<Child, String> {
        #[cfg(target_os = "windows")]
        let mut cmd = {
            let mut c = spawn::command("cmd");
            c.args(["/C", command]);
            c
        };
        #[cfg(not(target_os = "windows"))]
        let mut cmd = {
            let mut c = spawn::command("sh");
            c.args(["-c", command]);
            c
        };

        cmd.current_dir(cwd)
            .env("TERM", "dumb")
            // Colour in captured output is escape codes the model pays for
            // and cannot read.
            .env("NO_COLOR", "1")
            .env("CI", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        /*
          Its own process group, so there is something to kill later.

          What we spawn is `sh -c "pnpm -s dev"`. What that becomes is
          `sh` → `pnpm` → `next` → a worker per core, and `Child::kill`
          ends the first of those. The rest carry on: `next` keeps port
          3000, the window's Stop button reports success, and the only
          way to get the port back is Activity Monitor. That is the
          bug — Stop was stopping something, just not the thing whose
          name was on the row.

          `process_group(0)` makes the child a group leader, so the
          whole tree below it shares one id and `stop` can signal all
          of it at once. Stable since 1.64 and the reason this needs no
          `pre_exec` block of its own.
        */
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        cmd.spawn()
            .map_err(|e| format!("could not run `{command}`: {e}"))
    }

    /// Starts the two reader threads that keep the pipes from filling.
    fn drain(child: &mut Child) -> Arc<Mutex<Vec<String>>> {
        let lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

        for stream in [
            child.stdout.take().map(Readable::Out),
            child.stderr.take().map(Readable::Err),
        ]
        .into_iter()
        .flatten()
        {
            let lines = Arc::clone(&lines);
            std::thread::spawn(move || {
                let reader: Box<dyn BufRead + Send> = match stream {
                    Readable::Out(out) => Box::new(BufReader::new(out)),
                    Readable::Err(err) => Box::new(BufReader::new(err)),
                };
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(mut lines) = lines.lock() {
                        lines.push(line);
                    }
                }
            });
        }
        lines
    }
}

enum Readable {
    Out(std::process::ChildStdout),
    Err(std::process::ChildStderr),
}

impl Shell for SystemShell {
    fn run(&self, command: &str, cwd: &Path, timeout: Duration) -> Result<Finished, String> {
        // No owner, so nothing can ask for it to be let go, so the
        // `Moved` arm is unreachable rather than merely unlikely.
        match self.watch(command, cwd, timeout, "", &|_| {})? {
            Watched::Done(done) => Ok(done),
            Watched::Moved { id, .. } => {
                Err(format!("`{command}` was moved to the background as {id}"))
            }
        }
    }

    fn watch(
        &self,
        command: &str,
        cwd: &Path,
        timeout: Duration,
        owner: &str,
        on_line: &(dyn Fn(&str) + Sync),
    ) -> Result<Watched, String> {
        let started = Instant::now();
        let mut child = Self::spawn(command, cwd)?;
        let lines = Self::drain(&mut child);

        // How much of the buffer has been reported. The readers append
        // and never remove, so a cursor is the whole of the bookkeeping.
        let mut reported = 0usize;
        let flush = |lines: &Mutex<Vec<String>>, reported: &mut usize| {
            let Ok(held) = lines.lock() else { return };
            while *reported < held.len() {
                on_line(&held[*reported]);
                *reported += 1;
            }
        };

        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code().unwrap_or(-1),
                Ok(None) => {}
                Err(e) => return Err(format!("`{command}` could not be waited for: {e}")),
            }
            flush(&lines, &mut reported);

            /*
              Asked to let go of it.

              Everything the background registry needs is already in
              hand — the child and the buffer its reader threads are
              filling — so this is a handoff rather than a restart.
              The command keeps running, the same reader threads keep
              draining it, and the output already collected goes with
              it, so `bash_output` shows the whole thing rather than
              only what arrived after the key was pressed.
            */
            if let Some(id) = self.wanted_detached(owner) {
                let seen = lines.lock().map(|held| held.len()).unwrap_or(0);
                self.adopt(id.clone(), command, owner, child, lines)?;
                return Ok(Watched::Moved { id, lines: seen });
            }

            if started.elapsed() >= timeout {
                // Killed, not merely abandoned: a command left running after
                // its timeout is how an agent ends the afternoon with eleven
                // dev servers it has forgotten about. The tree with it —
                // the eleven dev servers are the grandchildren, not the
                // `sh` that was timed out.
                stop_tree(&mut child);
                timed_out = true;
                break -1;
            }
            std::thread::sleep(Duration::from_millis(15));
        };

        // The readers may still be a line behind the exit.
        std::thread::sleep(Duration::from_millis(20));
        flush(&lines, &mut reported);
        let output = lines.lock().map_err(|e| e.to_string())?.clone();

        Ok(Watched::Done(Finished {
            output,
            status,
            timed_out,
            ms: started.elapsed().as_millis() as u64,
        }))
    }

    fn detach(&self, owner: &str) -> Result<String, String> {
        if owner.is_empty() {
            return Err("nothing is running here to move".into());
        }
        let id = format!("bg_{}", self.next.fetch_add(1, Ordering::SeqCst) + 1);
        self.detaching
            .lock()
            .map_err(|e| e.to_string())?
            .insert(owner.to_string(), id.clone());
        Ok(id)
    }

    fn start(&self, command: &str, cwd: &Path, owner: &str) -> Result<String, String> {
        let mut child = Self::spawn(command, cwd)?;
        let lines = Self::drain(&mut child);
        let id = format!("bg_{}", self.next.fetch_add(1, Ordering::SeqCst) + 1);

        let child = Arc::new(Mutex::new(child));
        let done = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(None));

        // One waiter thread per job: `try_wait` from `poll` would work, but
        // only while somebody is polling, and a finished job nobody asked
        // about would stay a zombie until the session ended.
        {
            let child = Arc::clone(&child);
            let done = Arc::clone(&done);
            let status = Arc::clone(&status);
            std::thread::spawn(move || loop {
                let finished = child.lock().ok().and_then(|mut c| c.try_wait().ok().flatten());
                if let Some(code) = finished {
                    if let Ok(mut status) = status.lock() {
                        *status = Some(code.code().unwrap_or(-1));
                    }
                    done.store(true, Ordering::SeqCst);
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            });
        }

        self.jobs.lock().map_err(|e| e.to_string())?.insert(
            id.clone(),
            Job {
                command: command.to_string(),
                owner: owner.to_string(),
                child,
                lines,
                done,
                status,
                started: Instant::now(),
            },
        );
        Ok(id)
    }

    fn poll(&self, id: &str, from: usize) -> Result<Running, String> {
        // The job's handles are taken out from under the registry lock and
        // the lock released: reading a long buffer while holding it would
        // block every other job's poll and the window's own listing.
        let (lines, done, status) = {
            let jobs = self.jobs.lock().map_err(|e| e.to_string())?;
            let job = jobs
                .get(id)
                .ok_or_else(|| format!("no background task `{id}`"))?;
            (
                Arc::clone(&job.lines),
                Arc::clone(&job.done),
                Arc::clone(&job.status),
            )
        };

        let code = *status.lock().map_err(|e| e.to_string())?;
        let all = lines.lock().map_err(|e| e.to_string())?;
        Ok(Running {
            id: id.to_string(),
            lines: all.iter().skip(from).cloned().collect(),
            total: all.len(),
            finished: done.load(Ordering::SeqCst),
            status: code,
        })
    }

    fn kill(&self, id: &str) -> Result<(), String> {
        let child = {
            let jobs = self.jobs.lock().map_err(|e| e.to_string())?;
            let job = jobs
                .get(id)
                .ok_or_else(|| format!("no background task `{id}`"))?;
            Arc::clone(&job.child)
        };
        let mut child = child.lock().map_err(|e| e.to_string())?;
        stop_tree(&mut child);
        Ok(())
    }

    fn running(&self) -> Vec<(String, String)> {
        let Ok(jobs) = self.jobs.lock() else {
            return Vec::new();
        };
        jobs.iter()
            .filter(|(_, job)| !job.done.load(Ordering::SeqCst))
            .map(|(id, job)| (id.clone(), job.command.clone()))
            .collect()
    }

    fn jobs(&self) -> Vec<JobState> {
        let Ok(jobs) = self.jobs.lock() else {
            return Vec::new();
        };
        let mut all: Vec<JobState> = jobs
            .iter()
            .map(|(id, job)| JobState {
                id: id.clone(),
                command: job.command.clone(),
                owner: job.owner.clone(),
                finished: job.done.load(Ordering::SeqCst),
                status: job.status.lock().ok().and_then(|s| *s),
                ms: job.started.elapsed().as_millis() as u64,
                lines: job.lines.lock().map(|l| l.len()).unwrap_or(0),
            })
            .collect();
        // Oldest first, so a list of three does not reshuffle itself
        // between two polls a second apart. `ms` counts *up*, so the
        // oldest is the largest and the key is negated.
        all.sort_by_key(|job| std::cmp::Reverse(job.ms));
        all
    }
}

impl Drop for SystemShell {
    /// A background command belongs to the session that started it.
    ///
    /// Without this, closing the window leaves its `npm run dev` holding
    /// port 1420 against the next one, with nothing on screen to blame.
    fn drop(&mut self) {
        let Ok(jobs) = self.jobs.lock() else { return };
        for job in jobs.values() {
            if let Ok(mut child) = job.child.lock() {
                stop_tree(&mut child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Skipped on Windows, where the command strings differ; the logic under
    /// test is the draining and the timeout, not the shell's dialect.
    #[cfg(not(target_os = "windows"))]
    mod posix {
        use super::*;

        fn cwd() -> std::path::PathBuf {
            std::env::temp_dir()
        }

        #[test]
        fn output_comes_back_in_the_order_it_was_written() {
            let shell = SystemShell::new();
            let done = shell
                .run("echo one; echo two", &cwd(), Duration::from_secs(5))
                .unwrap();
            assert_eq!(done.status, 0);
            assert_eq!(done.output, vec!["one", "two"]);
            assert!(!done.timed_out);
        }

        #[test]
        fn stderr_is_captured_alongside_stdout() {
            let shell = SystemShell::new();
            let done = shell
                .run("echo out; echo err 1>&2", &cwd(), Duration::from_secs(5))
                .unwrap();
            assert!(done.output.contains(&"out".to_string()));
            assert!(done.output.contains(&"err".to_string()));
        }

        #[test]
        fn a_failing_command_returns_its_code_rather_than_an_error() {
            // A non-zero exit is an answer the model has to see, not a
            // failure of the tool.
            let shell = SystemShell::new();
            let done = shell.run("exit 3", &cwd(), Duration::from_secs(5)).unwrap();
            assert_eq!(done.status, 3);
        }

        #[test]
        fn a_command_that_floods_its_pipe_still_finishes() {
            // The deadlock this module exists to avoid: a full pipe buffer
            // blocks the child writing while the parent waits for the exit.
            let shell = SystemShell::new();
            let done = shell
                .run("seq 1 20000", &cwd(), Duration::from_secs(20))
                .unwrap();
            assert_eq!(done.status, 0);
            assert_eq!(done.output.len(), 20_000);
        }

        #[test]
        fn a_timeout_kills_rather_than_abandons() {
            let shell = SystemShell::new();
            let done = shell
                .run("sleep 30", &cwd(), Duration::from_millis(200))
                .unwrap();
            assert!(done.timed_out);
            assert!(done.ms < 5_000, "it waited the whole 30 seconds");
        }

        #[test]
        fn a_running_command_can_be_let_go_of_and_keeps_running() {
            /*
              The whole point: the person watching a long command
              decides it is going to be a while and wants the agent
              back. Killing it would lose the work already done, and
              waiting is what they are trying not to do.

              So the command is handed to the background registry
              mid-flight — the same child, the same reader threads —
              and the output collected before the handoff goes with
              it. `first` was printed while it was still in the
              foreground, and a poll afterwards must still see it.
            */
            let shell = SystemShell::new();
            let id = shell.detach("window").unwrap();

            let watched = shell
                .watch(
                    "echo first; sleep 30",
                    &cwd(),
                    Duration::from_secs(30),
                    "window",
                    &|_| {},
                )
                .unwrap();

            match watched {
                Watched::Moved { id: got, .. } => assert_eq!(got, id),
                Watched::Done(_) => panic!("it waited instead of letting go"),
            }

            /*
              The buffer is shared, not copied: the reader threads that
              were draining this child in the foreground are the same
              ones filling it now. So `first` arrives whether it had
              been flushed at the moment of the handoff or not — which
              is the property worth asserting, and the reason the
              handoff passes the `Arc` rather than the lines.
            */
            std::thread::sleep(Duration::from_millis(300));
            let seen = shell.poll(&id, 0).unwrap();
            assert!(!seen.finished, "it was killed rather than let go");
            assert_eq!(seen.lines, vec!["first"], "the output before the handoff was lost");

            shell.kill(&id).unwrap();
        }

        #[test]
        fn letting_go_once_does_not_let_go_of_the_next_command_too() {
            // The request is for the command that was running when the
            // key was pressed. A flag left set would move the next one.
            let shell = SystemShell::new();
            let id = shell.detach("window").unwrap();

            let first = shell
                .watch("sleep 30", &cwd(), Duration::from_secs(30), "window", &|_| {})
                .unwrap();
            assert!(matches!(first, Watched::Moved { .. }));

            let second = shell
                .watch("echo done", &cwd(), Duration::from_secs(5), "window", &|_| {})
                .unwrap();
            match second {
                Watched::Done(done) => assert_eq!(done.output, vec!["done"]),
                Watched::Moved { .. } => panic!("the next command was moved as well"),
            }
            shell.kill(&id).unwrap();
        }

        #[test]
        fn a_command_nobody_asked_about_finishes_the_ordinary_way() {
            // The path every other command takes, which must not have
            // changed at all.
            let shell = SystemShell::new();
            let watched = shell
                .watch("echo hi", &cwd(), Duration::from_secs(5), "window", &|_| {})
                .unwrap();
            match watched {
                Watched::Done(done) => {
                    assert_eq!(done.status, 0);
                    assert_eq!(done.output, vec!["hi"]);
                }
                Watched::Moved { .. } => panic!("it was moved without being asked"),
            }
        }

        #[test]
        fn a_background_task_can_be_polled_as_it_goes_and_then_killed() {
            let shell = SystemShell::new();
            let id = shell
                .start("echo first; sleep 30", &cwd(), "window")
                .unwrap();

            // Give the echo time to land.
            std::thread::sleep(Duration::from_millis(300));
            let first = shell.poll(&id, 0).unwrap();
            assert_eq!(first.lines, vec!["first"]);
            assert!(!first.finished);

            // Asking again from where we left off returns nothing new.
            let second = shell.poll(&id, first.total).unwrap();
            assert!(second.lines.is_empty());

            assert_eq!(shell.running().len(), 1);
            shell.kill(&id).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            assert!(shell.poll(&id, 0).unwrap().finished);
        }

        /// Whether a process is still there, asked the only way that
        /// does not depend on it being our child.
        fn alive(pid: i32) -> bool {
            // SAFETY: signal 0 delivers nothing and only reports whether
            // the pid exists, which is the whole question.
            unsafe { libc::kill(pid, 0) == 0 }
        }

        #[test]
        fn stopping_a_background_job_takes_the_tree_with_it() {
            /*
              The bug, as a test.

              `pnpm -s dev` is `sh` → `pnpm` → `next` → workers, and
              `Child::kill` ended the `sh`. The dev server went on
              holding port 3000 while the window reported it stopped —
              which is what "the Stop button does not work" was.

              `sleep 60 &` stands in for the dev server: a grandchild
              that outlives the shell that started it. Before the
              process group it survived `kill`; now it does not.
            */
            let shell = SystemShell::new();
            let id = shell
                .start("sleep 60 & echo $!; wait", &cwd(), "window")
                .unwrap();

            // The pid the shell printed, which is the grandchild's.
            let mut grandchild = None;
            for _ in 0..40 {
                if let Some(line) = shell.poll(&id, 0).ok().and_then(|s| s.lines.first().cloned()) {
                    grandchild = line.trim().parse::<i32>().ok();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let grandchild = grandchild.expect("the job should have printed a pid");
            assert!(alive(grandchild), "it should be running before it is stopped");

            shell.kill(&id).unwrap();

            let mut gone = false;
            for _ in 0..40 {
                if !alive(grandchild) {
                    gone = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(gone, "the child of the job outlived the job being stopped");
        }

        #[test]
        fn a_background_task_that_ends_on_its_own_is_noticed_without_polling() {
            let shell = SystemShell::new();
            let id = shell.start("echo bye", &cwd(), "window").unwrap();
            std::thread::sleep(Duration::from_millis(400));
            let state = shell.poll(&id, 0).unwrap();
            assert!(state.finished);
            assert_eq!(state.status, Some(0));
            assert!(shell.running().is_empty());
        }

        #[test]
        fn a_command_runs_where_it_was_told_to() {
            let dir = std::env::temp_dir().join("figy-shell-cwd");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("marker.txt"), "x").unwrap();

            let shell = SystemShell::new();
            let done = shell.run("ls", &dir, Duration::from_secs(5)).unwrap();
            assert!(done.output.contains(&"marker.txt".to_string()));
        }
    }

    #[test]
    fn an_unknown_background_id_is_an_answerable_error() {
        let shell = SystemShell::new();
        assert!(shell.poll("bg_99", 0).unwrap_err().contains("no background task"));
        assert!(shell.kill("bg_99").unwrap_err().contains("no background task"));
    }
}
