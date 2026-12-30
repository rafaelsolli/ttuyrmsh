//! What the agents run (builds, tests) gives way to the window and to the
//! agents themselves. With the same priority a build on every core made each
//! step from a key to its letter wait for its turn, some ten of them: 0.4 s
//! a letter in an agent's terminal (bench/busy.py, 2026-12-30).
//!
//! The program in the terminal's foreground, Claude Code, keeps its
//! priority: it writes what you type. All below it runs only when nothing
//! else wants the core (SCHED_IDLE), which what it starts inherits. Alone on
//! the computer, it runs as fast as ever. A lower priority alone (nice) was
//! not enough: with builds on every core the window still waited 0.1-0.2 s
//! of each second for its turn.
//! Linux only: there a thread's priority is its own, and anyone may lower it.

use std::time::Duration;

/// for what doesn't know the idle class (`top`, a kernel without it)
const NICE: i32 = 10;
const IDLE: i32 = 5;
const LOOK: Duration = Duration::from_secs(1);

pub fn start() {
    let _ = std::thread::Builder::new().name("give-way".into()).stack_size(128 << 10).spawn(|| loop {
        std::thread::sleep(LOOK);
        for (_, pid, _) in crate::term::running() {
            if let Some(front) = pid.and_then(foreground) {
                below(front).into_iter().for_each(lower);
            }
        }
    });
}

/// The process whose terminal `pid` is on has in its foreground, when it is
/// `pid` or comes from it.
fn foreground(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let front = front_of(&stat)?;
    (front == pid || below(pid).contains(&front)).then_some(front)
}

/// state, parent, group, session, terminal, the terminal's foreground group
fn front_of(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(5)?.parse().ok().filter(|p| *p > 1)
}

/// All that `pid` started, and what they did.
fn below(pid: u32) -> Vec<u32> {
    let mut all = vec![pid];
    let mut i = 0;
    while i < all.len() && all.len() < 5000 {
        for t in threads(all[i]) {
            let kids = std::fs::read_to_string(format!("/proc/{}/task/{t}/children", all[i])).unwrap_or_default();
            all.extend(kids.split_whitespace().filter_map(|k| k.parse::<u32>().ok()));
        }
        i += 1;
    }
    all.remove(0);
    all
}

fn threads(pid: u32) -> Vec<u32> {
    let dir = std::fs::read_dir(format!("/proc/{pid}/task"));
    dir.into_iter().flatten().flatten().filter_map(|t| t.file_name().to_str()?.parse().ok()).collect()
}

fn lower(pid: u32) {
    extern "C" {
        fn getpriority(which: i32, who: u32) -> i32;
        fn setpriority(which: i32, who: u32, prio: i32) -> i32;
        fn sched_getscheduler(tid: i32) -> i32;
        fn sched_setscheduler(tid: i32, policy: i32, param: *const i32) -> i32;
    }
    for t in threads(pid) {
        // SAFETY: plain system calls on a thread's number (0: PRIO_PROCESS);
        // one that has ended makes them fail
        unsafe {
            if getpriority(0, t) < NICE {
                setpriority(0, t, NICE);
            }
            // 0, 3: the usual class and the one for batches, not a real-time
            // one; the parameter is its priority there, none here
            if matches!(sched_getscheduler(t as i32), 0 | 3) {
                sched_setscheduler(t as i32, IDLE, &0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_in_front_is_read_past_any_name() {
        assert_eq!(front_of("42 (a) b (c) S 1 42 42 34816 77 4194304 0"), Some(77));
        assert_eq!(front_of("42 (sh) S 1 42 42 0 -1 4194304 0"), None, "no terminal");
    }

    #[test]
    fn what_a_process_started_goes_down_and_it_does_not() {
        let mut child = std::process::Command::new("sh").args(["-c", "sleep 20 & wait"]).spawn().unwrap();
        let nice = |p: u32| std::fs::read_to_string(format!("/proc/{p}/stat")).unwrap().rsplit_once(')').unwrap().1.split_whitespace().nth(16).unwrap().parse::<i32>().unwrap();
        let mut kids = Vec::new();
        for _ in 0..100 {
            kids = below(child.id());
            if !kids.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let was = nice(child.id());
        assert_eq!(kids.len(), 1);
        kids.iter().copied().for_each(lower);
        assert_eq!((nice(child.id()), nice(kids[0])), (was, was.max(NICE)));
        // the class, further on in the same line
        let class = |p: u32| std::fs::read_to_string(format!("/proc/{p}/stat")).unwrap().rsplit_once(')').unwrap().1.split_whitespace().nth(38).unwrap().parse::<i32>().unwrap();
        assert_eq!(class(kids[0]), IDLE);
        let _ = std::process::Command::new("kill").arg(kids[0].to_string()).status();
        let _ = child.kill();
        let _ = child.wait();
    }
}
