use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceEntry {
    pub reference: usize,
    pub message_id: String,
    pub thread_id: String,
    pub sender: String,
    pub subject: String,
    pub sent_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageIdentity {
    pub message_id: String,
    pub thread_id: String,
    pub sender: String,
    pub subject: String,
    pub sent_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignedReference {
    pub reference: usize,
    pub newly_assigned: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ReferenceTable {
    entries: Vec<ReferenceEntry>,
    by_message_id: HashMap<String, usize>,
}

impl ReferenceTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn assign(&mut self, identity: MessageIdentity) -> AssignedReference {
        if let Some(&reference) = self.by_message_id.get(&identity.message_id) {
            return AssignedReference {
                reference: reference,
                newly_assigned: false,
            };
        }
        let reference = self.entries.len() + 1;
        self.by_message_id
            .insert(identity.message_id.clone(), reference);
        self.entries.push(ReferenceEntry {
            reference: reference,
            message_id: identity.message_id,
            thread_id: identity.thread_id,
            sender: identity.sender,
            subject: identity.subject,
            sent_at: identity.sent_at,
        });
        AssignedReference {
            reference: reference,
            newly_assigned: true,
        }
    }

    pub fn get(&self, reference: usize) -> Option<&ReferenceEntry> {
        reference
            .checked_sub(1)
            .and_then(|index| self.entries.get(index))
    }

    pub fn reference_for_message(&self, message_id: &str) -> Option<usize> {
        self.by_message_id.get(message_id).copied()
    }

    pub fn contains(&self, reference: usize) -> bool {
        self.get(reference).is_some()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.by_message_id.clear();
    }

    pub fn cited_entries(&self, text: &str) -> Vec<ReferenceEntry> {
        extract_citations(text)
            .into_iter()
            .filter_map(|reference| self.get(reference).cloned())
            .collect()
    }
}

#[derive(Clone, Default)]
pub struct ReferenceStore {
    inner: Arc<Mutex<ReferenceTable>>,
}

impl ReferenceStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn assign(&self, identity: MessageIdentity) -> Result<AssignedReference, String> {
        Ok(self.lock()?.assign(identity))
    }

    pub fn get(&self, reference: usize) -> Result<Option<ReferenceEntry>, String> {
        Ok(self.lock()?.get(reference).cloned())
    }

    pub fn reference_for_message(&self, message_id: &str) -> Result<Option<usize>, String> {
        Ok(self.lock()?.reference_for_message(message_id))
    }

    pub fn contains(&self, reference: usize) -> Result<bool, String> {
        Ok(self.lock()?.contains(reference))
    }

    pub fn len(&self) -> Result<usize, String> {
        Ok(self.lock()?.len())
    }

    pub fn is_empty(&self) -> Result<bool, String> {
        Ok(self.lock()?.is_empty())
    }

    pub fn clear(&self) -> Result<(), String> {
        self.lock()?.clear();
        Ok(())
    }

    pub fn cited_entries(&self, text: &str) -> Result<Vec<ReferenceEntry>, String> {
        Ok(self.lock()?.cited_entries(text))
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, ReferenceTable>, String> {
        self.inner
            .lock()
            .map_err(|_| "AI reference table lock poisoned".to_owned())
    }
}

pub fn extract_citations(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut cited = BTreeSet::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'[' {
            index += 1;
            continue;
        }
        let start = index + 1;
        let Some(end) = marker_end(bytes, start) else {
            index += 1;
            continue;
        };
        if let Some(number) = text[start..end].parse::<usize>().ok().filter(|value| *value >= 1) {
            cited.insert(number);
        }
        index = end + 1;
    }
    cited.into_iter().collect()
}

fn marker_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    (end > start && bytes.get(end) == Some(&b']')).then_some(end)
}
