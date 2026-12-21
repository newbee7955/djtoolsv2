//! A request-scoped return channel. Only explicit Q&A streams are visible to the owner.
use anyhow::{ensure, Result};
use dj_studio::Server;
use std::{
    cell::RefCell,
    process::ChildStdin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
pub type Pipe = Arc<Mutex<ChildStdin>>;
pub type Cancel = Arc<AtomicBool>;
struct Active {
    sink: Pipe,
    stop: Cancel,
    stream: bool,
}
thread_local! {static ACTIVE:RefCell<Option<Active>>=const{RefCell::new(None)};}
pub struct Guard;
impl Guard {
    pub fn start(sink: &Pipe, stop: &Cancel, stream: bool) -> Self {
        ACTIVE.set(Some(Active {
            sink: sink.clone(),
            stop: stop.clone(),
            stream,
        }));
        Self
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        ACTIVE.set(None)
    }
}
pub fn streaming() -> bool {
    ACTIVE.with_borrow(|v| v.as_ref().is_some_and(|a| a.stream))
}
pub fn check() -> Result<()> {
    ensure!(
        !ACTIVE.with_borrow(|v| v.as_ref().is_some_and(|a| a.stop.load(Ordering::Acquire))),
        "操作已取消"
    );
    Ok(())
}
pub fn chunk(part: &str) -> Result<()> {
    check()?;
    ACTIVE.with_borrow(|active| {
        if let Some(a) = active.as_ref().filter(|a| a.stream) {
            dj_studio::write(
                &mut *a.sink.lock().unwrap(),
                &Server::Progress(part.to_owned()),
            )?;
        }
        Ok(())
    })
}
pub fn report(part: &str) {
    ACTIVE.with_borrow(|active| {
        if let Some(a) = active.as_ref() {
            let _ = dj_studio::write(
                &mut *a.sink.lock().unwrap(),
                &Server::Status {
                    message: part.to_owned(),
                    percent: None,
                },
            );
        }
    });
}
pub fn report_progress(message: impl Into<String>, percent: u8) {
    ACTIVE.with_borrow(|active| {
        if let Some(a) = active.as_ref() {
            let _ = dj_studio::write(
                &mut *a.sink.lock().unwrap(),
                &Server::Status {
                    message: message.into(),
                    percent: Some(percent.min(100)),
                },
            );
        }
    });
}
