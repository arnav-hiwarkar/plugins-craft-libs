use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub type Outputs<V> = Arc<[Arc<V>]>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Key(pub(crate) [u8; 32]);

const MAX_ENTRIES: usize = 8192;

pub(crate) struct Cache<V> {
    entries: HashMap<Key, (Outputs<V>, usize, u64)>,
    order: BTreeMap<u64, Key>,
    bytes: usize,
    cap: usize,
    tick: u64,
}

impl<V> Cache<V> {
    pub(crate) fn new(cap: usize) -> Self {
        Self { entries: HashMap::new(), order: BTreeMap::new(), bytes: 0, cap, tick: 0 }
    }

    pub(crate) fn get(&mut self, key: Key) -> Option<Outputs<V>> {
        self.tick += 1;
        let tick = self.tick;
        let entry = self.entries.get_mut(&key)?;
        self.order.remove(&entry.2);
        entry.2 = tick;
        self.order.insert(tick, key);
        Some(entry.0.clone())
    }

    pub(crate) fn put(&mut self, key: Key, outputs: Outputs<V>, bytes: usize) {
        if bytes == 0 || bytes > self.cap {
            return;
        }
        self.remove(key);
        self.tick += 1;
        self.entries.insert(key, (outputs, bytes, self.tick));
        self.order.insert(self.tick, key);
        self.bytes += bytes;
        while self.bytes > self.cap || self.entries.len() > MAX_ENTRIES {
            let Some((_, oldest)) = self.order.pop_first() else { break };
            if let Some((_, size, _)) = self.entries.remove(&oldest) {
                self.bytes -= size;
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    fn remove(&mut self, key: Key) {
        if let Some((_, size, tick)) = self.entries.remove(&key) {
            self.order.remove(&tick);
            self.bytes -= size;
        }
    }
}
