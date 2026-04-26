use std::os::unix::io::RawFd;
use std::sync::Mutex;

#[cfg(target_os = "linux")]
use nix::poll::{poll, PollFd, PollFlags, PollTimeout};

pub type FdHandler = Box<dyn FnMut() -> bool + Send>;

#[allow(dead_code)]
struct Entry {
    fd: RawFd,
    handler: FdHandler,
}

static REGISTRY: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

pub fn add<F>(fd: RawFd, handler: F)
where
    F: FnMut() -> bool + Send + 'static,
{
    set_nonblocking(fd);
    REGISTRY.lock().unwrap().push(Entry {
        fd,
        handler: Box::new(handler),
    });
}

fn set_nonblocking(fd: RawFd) {
    use libc::{fcntl, F_GETFL, F_SETFL, O_NONBLOCK};
    unsafe {
        let flags = fcntl(fd, F_GETFL, 0);
        if flags >= 0 {
            fcntl(fd, F_SETFL, flags | O_NONBLOCK);
        }
    }
}

#[cfg(target_os = "linux")]
pub fn run_once(timeout_ms: i32) -> i32 {
    let mut reg = REGISTRY.lock().unwrap();
    if reg.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(timeout_ms.max(0) as u64));
        return 0;
    }

    let mut pfds: Vec<PollFd> = reg
        .iter()
        .map(|e| PollFd::new(unsafe { std::os::fd::BorrowedFd::borrow_raw(e.fd) }, PollFlags::POLLIN))
        .collect();

    let timeout = PollTimeout::try_from(timeout_ms).unwrap_or(PollTimeout::NONE);
    let n = match poll(&mut pfds, timeout) {
        Ok(n) => n,
        Err(_) => return -1,
    };

    if n <= 0 {
        return 0;
    }

    let mut hit = 0;
    let revents: Vec<Option<PollFlags>> = pfds.iter().map(|p| p.revents()).collect();
    for (i, ev) in revents.iter().enumerate() {
        let Some(ev) = ev else { continue };
        if ev.contains(PollFlags::POLLIN) {
            if (reg[i].handler)() {
                hit = 1;
            }
        }
    }
    hit
}

#[cfg(not(target_os = "linux"))]
pub fn run_once(timeout_ms: i32) -> i32 {
    std::thread::sleep(std::time::Duration::from_millis(timeout_ms.max(0) as u64));
    0
}
