//! Timing instrumentation only for the paired Release benchmark builds.
use super::*;
use std::{
    cell::Cell,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
thread_local! {
    static ARMED:Cell<bool>=const{Cell::new(false)};
    static DONE:Cell<bool>=const{Cell::new(false)};
}
impl Desktop {
    pub(crate) fn measure(&self, w: &mut Window, cx: &Context<Self>) {
        if DONE.get() || ARMED.get() || self.busy || !self.measure_ready() {
            return;
        }
        let Some(path) = std::env::var_os("DJ_PERF") else {
            return;
        };
        let profile = std::env::var("DOUJIAO_PROFILE").unwrap_or_default();
        if !profile.starts_with("perf-") {
            return;
        }
        let entity = cx.weak_entity();
        ARMED.set(true);
        w.on_next_frame(move|w,cx|{
            ARMED.set(false);
            thread_local!{
                static METER:std::cell::RefCell<(u128,Vec<u128>,Option<Instant>)>=const{std::cell::RefCell::new((0,Vec::new(),None))};
            }
            METER.with(|slot|{
                let mut m=slot.borrow_mut();
                if let Some(s)=m.2.take(){m.1.push(s.elapsed().as_micros())}
                else {m.0=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros();}
                if m.1.len()==24 {
                    DONE.set(true);
                    let text=format!("{} {} {:?}\n",m.0,std::process::id(),m.1);
                    std::fs::write(path,text).unwrap();
                    return
                }
                let index=m.1.len();
                m.2=Some(Instant::now());
                let _=entity.update(cx,|s,cx|s.measure_event(index,w,cx));
            });
        })
    }
}
