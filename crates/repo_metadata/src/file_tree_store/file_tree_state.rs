use std::collections::HashSet;
use std::iter;
use std::sync::{Arc, Mutex, PoisonError};

use ignore::gitignore::Gitignore;
use warp_util::standardized_path::StandardizedPath;

use crate::file_tree_store::persistent_map::PersistentMap;
use crate::file_tree_store::{FileTreeDirectoryEntryState, FileTreeEntry, FileTreeEntryState};
use crate::{BuildTreeError, DirectoryEntry, Entry};

type SortedChildren = Arc<Vec<Arc<StandardizedPath>>>;
type ChildSet = Arc<HashSet<Arc<StandardizedPath>>>;

#[derive(Debug, Default)]
struct SortedChildrenCache(Mutex<PersistentMap<Arc<StandardizedPath>, SortedChildren>>);

impl Clone for SortedChildrenCache {
    fn clone(&self) -> Self {
        Self(Mutex::new(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        ))
    }
}

#[derive(Debug, Clone)]
pub(super) struct FileTreeMapStore {
    state_map: PersistentMap<Arc<StandardizedPath>, FileTreeEntryState>,
    parent_to_child_map: PersistentMap<Arc<StandardizedPath>, ChildSet>,
    /// Children of a directory in display order, dropped for a directory whenever its children
    /// change.
    sorted_children: SortedChildrenCache,
}

impl From<Entry> for FileTreeMapStore {
    fn from(value: Entry) -> Self {
        match value {
            Entry::File(file) => Self::new_for_entry(FileTreeEntryState::File(file.into())),
            Entry::Directory(dir) => {
                let dir_path: Arc<StandardizedPath> = Arc::new(dir.path);
                let entry = FileTreeEntryState::Directory(FileTreeDirectoryEntryState {
                    path: dir_path.clone(),
                    ignored: dir.ignored,
                    loaded: dir.loaded,
                });

                let mut file_tree_map = Self::new_for_entry(entry);
                for child in dir.children {
                    file_tree_map.append_entry(dir_path.clone(), child);
                }
                file_tree_map
            }
        }
    }
}

impl FileTreeMapStore {
    pub fn new_for_directory(directory_path: Arc<StandardizedPath>) -> Self {
        let directory = FileTreeEntryState::Directory(FileTreeDirectoryEntryState {
            path: directory_path.clone(),
            ignored: false,
            loaded: true,
        });

        let mut state_map = PersistentMap::default();
        state_map.insert(directory_path, directory);

        Self {
            state_map,
            parent_to_child_map: Default::default(),
            sorted_children: Default::default(),
        }
    }

    pub fn new_for_entry(entry: FileTreeEntryState) -> Self {
        let mut state_map = PersistentMap::default();
        state_map.insert(entry.path_arc(), entry);

        Self {
            state_map,
            parent_to_child_map: Default::default(),
            sorted_children: Default::default(),
        }
    }

    fn sorted_children_cache(
        &mut self,
    ) -> &mut PersistentMap<Arc<StandardizedPath>, SortedChildren> {
        self.sorted_children
            .0
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn invalidate_sorted_children(&mut self, directory: &StandardizedPath) {
        self.sorted_children_cache().remove(directory);
    }

    /// Children of `directory` ordered by `sort`, computed once until the directory's children
    /// change.
    pub fn sorted_children(
        &self,
        directory: &StandardizedPath,
        sort: impl FnOnce(&mut Vec<Arc<StandardizedPath>>),
    ) -> SortedChildren {
        let cached = self
            .sorted_children
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(directory)
            .cloned();
        if let Some(cached) = cached {
            return cached;
        }
        let mut children: Vec<_> = self.children(directory).cloned().collect();
        sort(&mut children);
        let children = Arc::new(children);
        if let Some((key, _)) = self.state_map.get_key_value(directory) {
            self.sorted_children
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key.clone(), children.clone());
        }
        children
    }

    fn append_entry(&mut self, parent_path: Arc<StandardizedPath>, entry: Entry) {
        match entry {
            Entry::File(file) => {
                self.insert_child(parent_path, FileTreeEntryState::File(file.into()));
            }
            Entry::Directory(dir) => {
                let directory_path: Arc<StandardizedPath> = Arc::new(dir.path);
                let entry = FileTreeEntryState::Directory(FileTreeDirectoryEntryState {
                    path: directory_path.clone(),
                    ignored: dir.ignored,
                    loaded: dir.loaded,
                });
                self.insert_child(parent_path, entry);
                for child in dir.children {
                    self.append_entry(directory_path.clone(), child);
                }
            }
        }
    }

    pub fn remove(&mut self, path: &StandardizedPath) -> Option<FileTreeEntryState> {
        let removed = self.remove_item_and_parent(path);

        let children = self
            .parent_to_child_map
            .remove(path)
            .map(Arc::unwrap_or_clone)
            .into_iter()
            .flatten();
        for child in children {
            self.remove(&child);
        }

        removed
    }

    fn remove_item_and_parent(&mut self, path: &StandardizedPath) -> Option<FileTreeEntryState> {
        let removed = self.state_map.remove(path);
        self.invalidate_sorted_children(path);

        if let Some(parent) = self.parent_directory(path) {
            self.invalidate_sorted_children(&parent);
            if let Some(children) = self.parent_to_child_map.get_mut(&parent) {
                Arc::make_mut(children).remove(path);
            }
        }

        removed
    }

    /// Returns the parent directory of the current path.
    ///
    /// ## Validation
    /// No validation is done to ensure that the returned path is actually the parent of the child.
    pub fn parent_directory(&self, path: &StandardizedPath) -> Option<Arc<StandardizedPath>> {
        let parent_dir = path.parent()?;
        self.state_map
            .get(&parent_dir)
            .and_then(FileTreeEntryState::as_directory)?;
        Some(Arc::new(parent_dir))
    }

    pub fn children(
        &self,
        path: &StandardizedPath,
    ) -> impl Iterator<Item = &Arc<StandardizedPath>> {
        if self
            .state_map
            .get(path)
            .and_then(FileTreeEntryState::as_directory)
            .is_none()
        {
            return itertools::Either::Left(iter::empty());
        };

        itertools::Either::Right(
            self.parent_to_child_map
                .get(path)
                .into_iter()
                .flat_map(|children| children.iter()),
        )
    }

    pub fn get(&self, path: &StandardizedPath) -> Option<&FileTreeEntryState> {
        self.state_map.get(path)
    }

    pub fn get_mut(&mut self, path: &StandardizedPath) -> Option<&mut FileTreeEntryState> {
        if let Some(parent) = path.parent() {
            self.invalidate_sorted_children(&parent);
        }
        self.state_map.get_mut(path)
    }

    fn get_as_directory(&self, path: &StandardizedPath) -> Option<&FileTreeDirectoryEntryState> {
        self.state_map
            .get(path)
            .and_then(FileTreeEntryState::as_directory)
    }

    pub fn contains(&self, path: &StandardizedPath) -> bool {
        self.state_map.contains_key(path)
    }

    pub fn contains_child(&self, parent_path: &StandardizedPath, child: &StandardizedPath) -> bool {
        if self
            .state_map
            .get(parent_path)
            .and_then(FileTreeEntryState::as_directory)
            .is_none()
        {
            return false;
        };

        self.parent_to_child_map
            .get(parent_path)
            .is_some_and(|children| children.contains(child))
    }

    pub fn insert_child(
        &mut self,
        parent_path: Arc<StandardizedPath>,
        child: FileTreeEntryState,
    ) -> Option<Arc<StandardizedPath>> {
        self.get_as_directory(&parent_path)?;
        self.invalidate_sorted_children(&parent_path);

        let child_path: Arc<StandardizedPath> = child.path_arc();
        self.state_map.insert(child_path.clone(), child);
        Arc::make_mut(self.parent_to_child_map.get_or_default(parent_path))
            .insert(child_path.clone());

        Some(child_path)
    }

    pub async fn load_at_path(
        &mut self,
        path: &StandardizedPath,
        gitignores: &mut Vec<Arc<Gitignore>>,
    ) -> Result<(), BuildTreeError> {
        let child_path: Arc<StandardizedPath> = Arc::new(path.clone());
        let mut entry = Entry::Directory(DirectoryEntry {
            path: path.clone(),
            children: vec![],
            ignored: false,
            loaded: true,
        });

        entry.load(gitignores).await?;
        self.insert_entry_at_path(child_path, entry);
        Ok(())
    }

    pub fn insert_entry_at_path(&mut self, path: Arc<StandardizedPath>, entry: Entry) {
        let child_entry_map = FileTreeEntry::from(entry);
        // The child was just constructed, so its `Arc` is unique and
        // `try_unwrap` avoids a clone; fall back to cloning only if it is
        // somehow shared.
        let child_store =
            Arc::try_unwrap(child_entry_map.state_map).unwrap_or_else(|arc| (*arc).clone());
        for directory in child_store.parent_to_child_map.keys() {
            self.invalidate_sorted_children(directory);
        }
        self.invalidate_sorted_children(&path);
        for (path, state) in child_store.state_map.iter() {
            self.state_map.insert(path.clone(), state.clone());
        }
        for (path, children) in child_store.parent_to_child_map.iter() {
            self.parent_to_child_map
                .insert(path.clone(), children.clone());
        }

        // ATODO test this
        if let Some(parent) = self.parent_directory(&path) {
            self.invalidate_sorted_children(&parent);
            Arc::make_mut(self.parent_to_child_map.get_or_default(parent)).insert(path);
        }
    }

    /// Renames the path in the tree from `path` to `new_path`.
    pub fn rename_path(&mut self, path: &StandardizedPath, new_path: &StandardizedPath) -> bool {
        self.sorted_children_cache().clear();
        // 1. Check if old path exists
        let old_path_arc = if let Some((k, _)) = self.state_map.get_key_value(path) {
            k.clone()
        } else {
            return false;
        };

        // 2. Check if new parent exists
        let Some(new_parent_path) = self.parent_directory(new_path) else {
            return false;
        };

        // 3. Remove from old parent's child list and from state map
        let Some(mut item) = self.remove_item_and_parent(path) else {
            return false;
        };

        // 3. Update item path
        let new_path_arc: Arc<StandardizedPath> = Arc::new(new_path.clone());
        match &mut item {
            FileTreeEntryState::File(f) => f.path = new_path_arc.clone(),
            FileTreeEntryState::Directory(d) => d.path = new_path_arc.clone(),
        }
        let is_directory = matches!(item, FileTreeEntryState::Directory(_));

        // 6. Insert into state_map with new key
        self.state_map.insert(new_path_arc.clone(), item);

        // 7. Add to new parent's child list
        Arc::make_mut(self.parent_to_child_map.get_or_default(new_parent_path))
            .insert(new_path_arc.clone());

        // 8. If directory, handle children
        if is_directory {
            // Move children list in parent_to_child_map
            if let Some(children) = self.parent_to_child_map.remove(&old_path_arc) {
                self.parent_to_child_map
                    .insert(new_path_arc.clone(), children.clone());

                // Recursively update paths for all descendants
                for child_path in children.iter() {
                    self.update_paths_recursive(child_path.clone(), path, new_path);
                }
            }
        }

        true
    }

    fn update_paths_recursive(
        &mut self,
        path: Arc<StandardizedPath>,
        from: &StandardizedPath,
        to: &StandardizedPath,
    ) {
        let Some(relative) = path.strip_prefix(from) else {
            return;
        };
        let new_child_path = Arc::new(to.join(relative));

        // Remove old entry
        if let Some(mut item) = self.remove_item_and_parent(&path) {
            match &mut item {
                FileTreeEntryState::File(f) => f.path = new_child_path.clone(),
                FileTreeEntryState::Directory(d) => d.path = new_child_path.clone(),
            }
            // Insert with new key.
            self.state_map.insert(new_child_path.clone(), item);

            // Update parent_to_child_map if it's a directory.
            if let Some(children) = self.parent_to_child_map.remove(&path) {
                self.parent_to_child_map
                    .insert(new_child_path.clone(), children.clone());
                for child in children.iter() {
                    self.update_paths_recursive(child.clone(), from, to);
                }
            }

            // Update parent's reference to this child
            if let Some(parent) = new_child_path.parent()
                && let Some(children) = self.parent_to_child_map.get_mut(&parent)
            {
                let children = Arc::make_mut(children);
                children.remove(&path);
                children.insert(new_child_path.clone());
            }
        }
    }
}
