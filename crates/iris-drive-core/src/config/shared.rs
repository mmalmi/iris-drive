use super::{AppConfig, NostrIdentityId, SharedFolder};
impl AppConfig {
    #[must_use]
    pub fn shared_folder(&self, share_id: NostrIdentityId) -> Option<&SharedFolder> {
        self.shared_folders
            .iter()
            .find(|share| share.share_id == share_id)
    }

    pub fn upsert_shared_folder(&mut self, shared_folder: SharedFolder) -> bool {
        if let Some(existing) = self
            .shared_folders
            .iter_mut()
            .find(|existing| existing.share_id == shared_folder.share_id)
        {
            *existing = shared_folder;
            false
        } else {
            self.shared_folders.push(shared_folder);
            true
        }
    }

    pub fn remove_shared_folder(&mut self, share_id: NostrIdentityId) -> Option<SharedFolder> {
        let pos = self
            .shared_folders
            .iter()
            .position(|share| share.share_id == share_id)?;
        Some(self.shared_folders.remove(pos))
    }

    pub(super) fn load_guest_rooms(&mut self, path: &std::path::Path) {
        if !self.guest_rooms.is_empty() {
            let store = path
                .parent()
                .and_then(|dir| crate::share_join::ShareJoinStore::load(dir).ok());
            for folder in &mut self.shared_folders {
                if let Some(room) = self.guest_rooms.get(&folder.share_id) {
                    folder.guest_room = room.clone();
                    if self
                        .profile
                        .as_ref()
                        .is_some_and(|s| s.app_key_pubkey == room.device)
                    {
                        folder.guest_room.openers = store
                            .iter()
                            .flat_map(|s| &s.received)
                            .filter(|l| {
                                l.share_id == folder.share_id
                                    && l.owner_profile_id == folder.owner_profile_id
                                    && l.pubkey().is_ok_and(|pk| room.links.contains(&pk))
                                    && crate::guest_room::matches_link(&folder.access, l)
                            })
                            .filter_map(|l| nostr_sdk::SecretKey::from_hex(&l.key).ok())
                            .collect();
                    }
                }
            }
        }
    }
    pub(super) fn capture_guest_rooms(&mut self) {
        self.guest_rooms = self
            .shared_folders
            .iter()
            .filter(|f| {
                f.guest_room.item.is_some()
                    || !f.guest_room.links.is_empty()
                    || !f.guest_room.writers.is_empty()
                    || !f.guest_room.contributors.is_empty()
            })
            .map(|f| (f.share_id, f.guest_room.clone()))
            .collect();
    }
}
