use std::borrow::Borrow;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash};
use std::sync::Arc;

const BITS: u32 = 4;
const WIDTH: usize = 1 << BITS;
const LEAF_CAPACITY: usize = 8;
const MAX_DEPTH: u32 = u64::BITS / BITS;

#[derive(Clone, Debug)]
enum Node<K, V> {
    Leaf(Vec<(u64, K, V)>),
    Branch([Option<Arc<Node<K, V>>>; WIDTH]),
}

fn slot(hash: u64, depth: u32) -> usize {
    ((hash >> (depth * BITS)) as usize) & (WIDTH - 1)
}

#[derive(Clone, Debug)]
pub(super) struct PersistentMap<K, V> {
    root: Arc<Node<K, V>>,
    hasher: RandomState,
}

impl<K, V> Default for PersistentMap<K, V> {
    fn default() -> Self {
        Self {
            root: Arc::new(Node::Leaf(Vec::new())),
            hasher: RandomState::new(),
        }
    }
}

impl<K: Hash + Eq + Clone, V: Clone> PersistentMap<K, V> {
    pub fn get_key_value<Q>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let hash = self.hasher.hash_one(key);
        let mut node = &*self.root;
        let mut depth = 0;
        loop {
            match node {
                Node::Leaf(items) => {
                    return items
                        .iter()
                        .find(|(h, k, _)| *h == hash && k.borrow() == key)
                        .map(|(_, k, v)| (k, v));
                }
                Node::Branch(children) => {
                    node = children[slot(hash, depth)].as_deref()?;
                    depth += 1;
                }
            }
        }
    }

    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.get_key_value(key).map(|(_, v)| v)
    }

    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.get_key_value(key).is_some()
    }

    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        if !self.contains_key(key) {
            return None;
        }
        let hash = self.hasher.hash_one(key);
        let mut node = Arc::make_mut(&mut self.root);
        let mut depth = 0;
        loop {
            match node {
                Node::Leaf(items) => {
                    return items
                        .iter_mut()
                        .find(|(h, k, _)| *h == hash && k.borrow() == key)
                        .map(|(_, _, v)| v);
                }
                Node::Branch(children) => {
                    node = Arc::make_mut(children[slot(hash, depth)].as_mut()?);
                    depth += 1;
                }
            }
        }
    }

    pub fn get_or_default(&mut self, key: K) -> &mut V
    where
        V: Default,
    {
        if !self.contains_key(&key) {
            self.insert(key.clone(), V::default());
        }
        self.get_mut(&key).expect("key was just inserted")
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let hash = self.hasher.hash_one(&key);
        Self::insert_at(Arc::make_mut(&mut self.root), hash, key, value, 0)
    }

    fn insert_at(node: &mut Node<K, V>, hash: u64, key: K, value: V, depth: u32) -> Option<V> {
        let items = match &mut *node {
            Node::Branch(children) => {
                let child = children[slot(hash, depth)]
                    .get_or_insert_with(|| Arc::new(Node::Leaf(Vec::new())));
                return Self::insert_at(Arc::make_mut(child), hash, key, value, depth + 1);
            }
            Node::Leaf(items) => items,
        };
        if let Some((_, _, old)) = items.iter_mut().find(|(h, k, _)| *h == hash && *k == key) {
            return Some(std::mem::replace(old, value));
        }
        items.push((hash, key, value));
        if items.len() > LEAF_CAPACITY && depth < MAX_DEPTH {
            let mut children: [Option<Arc<Node<K, V>>>; WIDTH] = std::array::from_fn(|_| None);
            for (h, k, v) in std::mem::take(items) {
                let child = children[slot(h, depth)]
                    .get_or_insert_with(|| Arc::new(Node::Leaf(Vec::new())));
                if let Some(Node::Leaf(leaf)) = Arc::get_mut(child) {
                    leaf.push((h, k, v));
                }
            }
            *node = Node::Branch(children);
        }
        None
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        if !self.contains_key(key) {
            return None;
        }
        let hash = self.hasher.hash_one(key);
        let mut node = Arc::make_mut(&mut self.root);
        let mut depth = 0;
        loop {
            match node {
                Node::Leaf(items) => {
                    let index = items
                        .iter()
                        .position(|(h, k, _)| *h == hash && k.borrow() == key)?;
                    return Some(items.swap_remove(index).2);
                }
                Node::Branch(children) => {
                    node = Arc::make_mut(children[slot(hash, depth)].as_mut()?);
                    depth += 1;
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.root = Arc::new(Node::Leaf(Vec::new()));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        let mut stack = vec![&*self.root];
        let mut leaf = [].iter();
        std::iter::from_fn(move || {
            loop {
                if let Some((_, k, v)) = leaf.next() {
                    return Some((k, v));
                }
                match stack.pop()? {
                    Node::Leaf(items) => leaf = items.iter(),
                    Node::Branch(children) => stack.extend(children.iter().flatten().map(|c| &**c)),
                }
            }
        })
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.iter().map(|(k, _)| k)
    }
}

#[cfg(test)]
#[path = "persistent_map_tests.rs"]
mod tests;
