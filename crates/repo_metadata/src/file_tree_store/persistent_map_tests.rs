use std::sync::atomic::{AtomicUsize, Ordering};

use super::PersistentMap;

static CLONES: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, PartialEq)]
struct Counted(usize);

impl Clone for Counted {
    fn clone(&self) -> Self {
        CLONES.fetch_add(1, Ordering::SeqCst);
        Counted(self.0)
    }
}

#[test]
fn mutation_after_snapshot_copies_only_the_touched_path() {
    let mut map = PersistentMap::default();
    for i in 0..10_000 {
        map.insert(i, Counted(i));
    }
    let snapshot = map.clone();
    CLONES.store(0, Ordering::SeqCst);

    map.insert(10_000, Counted(10_000));
    map.get_mut(&5).expect("present").0 = 50;
    assert_eq!(map.remove(&7), Some(Counted(7)));

    assert!(CLONES.load(Ordering::SeqCst) < 64);
    assert_eq!(snapshot.iter().count(), 10_000);
    assert_eq!(snapshot.get(&5), Some(&Counted(5)));
    assert_eq!(map.get(&5), Some(&Counted(50)));
    assert_eq!(snapshot.get(&7), Some(&Counted(7)));
    assert_eq!(map.get(&7), None);
    assert_eq!(snapshot.get(&10_000), None);
    assert_eq!(map.iter().count(), 10_000);
}

#[test]
fn insert_replaces_and_iterates_every_key() {
    let mut map = PersistentMap::default();
    for i in 0..1_000 {
        assert_eq!(map.insert(i, i), None);
    }
    assert_eq!(map.insert(3, 30), Some(3));
    let mut keys: Vec<_> = map.keys().copied().collect();
    keys.sort_unstable();
    assert_eq!(keys, (0..1_000).collect::<Vec<_>>());
    assert_eq!(map.get(&3), Some(&30));
    map.clear();
    assert_eq!(map.iter().count(), 0);
    assert_eq!(map.get(&3), None);
}
