use crate::jhash::julia_string_hash;

#[derive(Clone, Debug, PartialEq)]
pub struct JuliaDictStorage<T> {
    slots: Vec<Option<(String, T)>>,
    count: usize,
}

fn tablesz(value: usize) -> usize {
    if value < 16 {
        16
    } else {
        1usize << (usize::BITS as usize - (value - 1).leading_zeros() as usize)
    }
}

impl<T: Clone> JuliaDictStorage<T> {
    pub fn new() -> JuliaDictStorage<T> {
        JuliaDictStorage {
            slots: Vec::new(),
            count: 0,
        }
    }

    pub fn from_pairs(pairs: Vec<(String, T)>) -> JuliaDictStorage<T> {
        let mut dictionary = JuliaDictStorage::new();
        dictionary.sizehint(pairs.len());
        for (key, value) in pairs {
            dictionary.insert(key, value);
        }
        dictionary
    }

    pub fn with_sizehint(size: usize) -> JuliaDictStorage<T> {
        let mut dictionary = JuliaDictStorage::new();
        dictionary.sizehint(size);
        dictionary
    }

    pub fn slot_copy(other: &JuliaDictStorage<T>) -> JuliaDictStorage<T> {
        other.clone()
    }

    fn sizehint(&mut self, size: usize) {
        let new_size = tablesz((3 * size).div_ceil(2));
        if new_size > self.slots.len() {
            self.rehash(new_size);
        }
    }

    fn rehash(&mut self, size: usize) {
        let new_size = tablesz(size);
        let old = std::mem::take(&mut self.slots);
        self.slots.resize_with(new_size, || None);
        for slot in old.into_iter().flatten() {
            let index = self.probe_empty(&slot.0);
            self.slots[index] = Some(slot);
        }
    }

    fn hashidx(&self, key: &str) -> usize {
        (julia_string_hash(key) as usize) & (self.slots.len() - 1)
    }

    fn probe_empty(&self, key: &str) -> usize {
        let size = self.slots.len();
        let mut index = self.hashidx(key);
        while self.slots[index].is_some() {
            index = (index + 1) & (size - 1);
        }
        index
    }

    pub fn insert(&mut self, key: String, value: T) {
        if self.slots.is_empty() {
            self.rehash(16);
        }
        let size = self.slots.len();
        let max_allowed = 16usize.max(size >> 6);
        let mut index = self.hashidx(&key);
        let mut probed = 0usize;
        loop {
            match &self.slots[index] {
                Some((existing, _)) if *existing == key => {
                    self.slots[index] = Some((key, value));
                    return;
                }
                Some(_) => {
                    probed += 1;
                    if probed > max_allowed {
                        self.rehash(size * 4);
                        self.insert(key, value);
                        return;
                    }
                    index = (index + 1) & (size - 1);
                }
                None => break,
            }
        }
        self.slots[index] = Some((key, value));
        self.count += 1;
        if self.count * 3 > size * 2 {
            self.rehash(self.count * 4);
        }
    }

    pub fn merge_from(&mut self, other: &JuliaDictStorage<T>) {
        self.sizehint(self.count + other.count);
        let pairs: Vec<_> = other
            .iter_pairs()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        for (key, value) in pairs {
            self.insert(key, value);
        }
    }

    pub fn iter_pairs(&self) -> impl Iterator<Item = &(String, T)> {
        self.slots.iter().filter_map(|slot| slot.as_ref())
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

impl<T: Clone> Default for JuliaDictStorage<T> {
    fn default() -> Self {
        Self::new()
    }
}
