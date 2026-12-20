//! Keep a small decoded first-paint set in the LRU. Everything in Standby
//! itself is encoded only and must not be passed to img() until resumed.
use super::{kit, Arc, Ctx, Image};
use std::hash::Hash;

pub(super) struct Standby<K>(Vec<(K, Arc<Image>)>);

impl<K: Eq + Hash + Clone> Standby<K> {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn park(
        &mut self,
        cache: &mut kit::ImageLru<K>,
        keys: impl Iterator<Item = K>,
        decoded_bytes: usize,
        mut first_paint_budget: usize,
        cx: &mut Ctx,
    ) {
        self.clear();
        let mut available = 512 * 1024;
        let mut warm = Vec::new();
        for key in keys.take(32) {
            let Some(value) = cache.get(&key) else {
                continue;
            };
            if warm.contains(&key) || self.0.iter().any(|(id, _)| *id == key) {
                continue;
            }
            let cost = decoded_bytes.saturating_add(value.bytes.len());
            if cost <= first_paint_budget {
                first_paint_budget -= cost;
                warm.push(key);
            } else if value.bytes.len() <= available {
                available -= value.bytes.len();
                self.0.push((key, value.clone()));
            }
        }
        cache.retain_keys(&warm, cx);
    }

    pub fn resume(&mut self, cache: &mut kit::ImageLru<K>, decoded_bytes: usize, cx: &mut Ctx) {
        for (key, value) in self.0.drain(..) {
            cache.insert(key, value, decoded_bytes, cx)
        }
    }
}
