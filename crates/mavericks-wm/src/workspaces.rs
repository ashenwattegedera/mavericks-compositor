/// Default fixed workspace count for the Mavericks floating WM.
pub const DEFAULT_WORKSPACE_COUNT: usize = 4;

/// Manages fixed virtual workspaces and window-to-workspace ownership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceManager {
    active: usize,
    workspaces: Vec<Vec<u64>>,
}

impl Default for WorkspaceManager {
    fn default() -> Self {
        Self::new(DEFAULT_WORKSPACE_COUNT)
    }
}

impl WorkspaceManager {
    /// Creates a workspace manager with `count.max(1)` workspaces, activating index `0`.
    pub fn new(count: usize) -> Self {
        Self {
            active: 0,
            workspaces: vec![Vec::new(); count.max(1)],
        }
    }

    /// Returns the total number of workspaces.
    pub fn count(&self) -> usize {
        self.workspaces.len()
    }

    /// Returns the active zero-based workspace index.
    pub fn active_index(&self) -> usize {
        self.active
    }

    /// Switches to `index` if in range, returning the new active index.
    pub fn switch_to(&mut self, index: usize) -> Option<usize> {
        if index < self.workspaces.len() {
            self.active = index;
            Some(index)
        } else {
            None
        }
    }

    /// Inserts `window_id` on top of the active workspace if not already tracked.
    pub fn insert_on_active(&mut self, window_id: u64) {
        if self.workspace_of(window_id).is_some() {
            return;
        }
        self.workspaces[self.active].push(window_id);
    }

    /// Moves an existing or new `window_id` onto workspace `index`.
    pub fn move_window_to(&mut self, window_id: u64, index: usize) -> bool {
        if index >= self.workspaces.len() {
            return false;
        }
        self.remove(window_id);
        self.workspaces[index].push(window_id);
        true
    }

    /// Removes `window_id` from whichever workspace owns it.
    pub fn remove(&mut self, window_id: u64) {
        for ws in &mut self.workspaces {
            ws.retain(|&id| id != window_id);
        }
    }

    /// Raises `window_id` to the top of its owning workspace stack.
    pub fn raise(&mut self, window_id: u64) {
        for ws in &mut self.workspaces {
            if let Some(pos) = ws.iter().position(|&id| id == window_id) {
                ws.remove(pos);
                ws.push(window_id);
                return;
            }
        }
    }

    /// Returns the workspace index owning `window_id`, if tracked.
    pub fn workspace_of(&self, window_id: u64) -> Option<usize> {
        self.workspaces
            .iter()
            .position(|ws| ws.contains(&window_id))
    }

    /// Returns whether `window_id` belongs to the currently active workspace.
    pub fn is_visible(&self, window_id: u64) -> bool {
        self.workspaces[self.active].contains(&window_id)
    }

    /// Returns window IDs on the active workspace in stacking order (bottom to top).
    pub fn active_windows(&self) -> &[u64] {
        &self.workspaces[self.active]
    }

    /// Returns the topmost window ID on the active workspace, if any.
    pub fn topmost_active(&self) -> Option<u64> {
        self.workspaces[self.active].last().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_WORKSPACE_COUNT, WorkspaceManager};

    #[test]
    fn workspaces_track_visibility_and_switching() {
        let mut mgr = WorkspaceManager::default();
        assert_eq!(mgr.count(), DEFAULT_WORKSPACE_COUNT);
        assert_eq!(mgr.active_index(), 0);

        mgr.insert_on_active(10);
        mgr.insert_on_active(11);
        assert!(mgr.is_visible(10));
        assert_eq!(mgr.topmost_active(), Some(11));

        mgr.raise(10);
        assert_eq!(mgr.topmost_active(), Some(10));

        assert_eq!(mgr.switch_to(2), Some(2));
        assert!(!mgr.is_visible(10));

        assert!(mgr.move_window_to(10, 2));
        assert!(mgr.is_visible(10));
        assert_eq!(mgr.workspace_of(10), Some(2));
        assert_eq!(mgr.workspace_of(11), Some(0));

        assert_eq!(mgr.switch_to(99), None);
    }
}
