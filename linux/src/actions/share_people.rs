#[allow(clippy::wildcard_imports)]
use super::*;

use std::cell::Cell;

use iris_drive_core::RankedShareContact;

fn contact_subtitle(contact: &RankedShareContact) -> String {
    if contact.follow_distance == Some(1) {
        return "You follow them".to_owned();
    }
    if contact.followed_by_friends > 0 {
        return if contact.followed_by_friends == 1 {
            "Followed by 1 friend".to_owned()
        } else {
            format!("Followed by {} friends", contact.followed_by_friends)
        };
    }
    if let Some(nip05) = contact.nip05.as_deref().filter(|s| !s.is_empty()) {
        return nip05.to_owned();
    }
    if contact.npub.len() > 18 {
        format!(
            "{}…{}",
            &contact.npub[..12],
            &contact.npub[contact.npub.len() - 6..]
        )
    } else {
        contact.npub.clone()
    }
}

fn dispatch_add_person(
    model: Rc<AppModel>,
    share_id: String,
    key: String,
    role: &'static str,
    display_name: String,
    entry: gtk::Entry,
    suggestions_box: gtk::Box,
    button: gtk::Button,
) {
    button.set_sensitive(false);
    let action = NativeAppAction::AddSharePerson {
        share_id,
        pubkey: key,
        role: role.into(),
        display_name: display_name.clone(),
    };
    glib::spawn_future_local(async move {
        let result = gtk::gio::spawn_blocking(move || dispatch_desktop_action(action)).await;
        match result {
            Ok(Ok(_)) => {
                entry.set_text("");
                while let Some(child) = suggestions_box.first_child() {
                    suggestions_box.remove(&child);
                }
                suggestions_box.set_visible(false);
                if display_name.is_empty() {
                    model.ui.notice.set_text("Person added to share");
                } else {
                    model
                        .ui
                        .notice
                        .set_text(&format!("Added {display_name} to share"));
                }
            }
            Ok(Err(error)) => model.ui.notice.set_text(&error),
            Err(_) => model.ui.notice.set_text("Could not add person"),
        }
        button.set_sensitive(true);
    });
}

pub(crate) fn append_add_people_section(model: &AppRef, body: &gtk::Box, share_id: &str) {
    let person_sep = gtk::Separator::new(gtk::Orientation::Horizontal);
    body.append(&person_sep);
    let person_heading = gtk::Label::new(Some("Add people"));
    person_heading.set_xalign(0.0);
    body.append(&person_heading);

    let person_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let person_entry = gtk::Entry::new();
    person_entry.set_placeholder_text(Some("Search name, nip05, or npub1..."));
    person_entry.set_hexpand(true);
    let role_list = gtk::StringList::new(&["Editor", "Reader"]);
    let role_dropdown = gtk::DropDown::new(Some(role_list), gtk::Expression::NONE);
    let add_person_btn = pill_button("Add");

    let suggestions_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    suggestions_box.set_visible(false);

    {
        let model = Rc::clone(model);
        let id = share_id.to_owned();
        let entry = person_entry.clone();
        let dropdown = role_dropdown.clone();
        let suggestions = suggestions_box.clone();
        add_person_btn.connect_clicked(move |button| {
            let key = entry.text().trim().to_string();
            if key.is_empty() {
                return;
            }
            let role = if dropdown.selected() == 1 {
                "reader"
            } else {
                "editor"
            };
            dispatch_add_person(
                Rc::clone(&model),
                id.clone(),
                key,
                role,
                String::new(),
                entry.clone(),
                suggestions.clone(),
                button.clone(),
            );
        });
    }

    let search_gen = Rc::new(Cell::new(0u64));
    {
        let model = Rc::clone(model);
        let id = share_id.to_owned();
        let dropdown = role_dropdown.clone();
        let suggestions = suggestions_box.clone();
        let add_btn = add_person_btn.clone();
        let generation = Rc::clone(&search_gen);
        person_entry.connect_changed(move |entry| {
            let next_gen = generation.get().wrapping_add(1);
            generation.set(next_gen);
            let query = entry.text().trim().to_string();
            if query.is_empty() {
                while let Some(child) = suggestions.first_child() {
                    suggestions.remove(&child);
                }
                suggestions.set_visible(false);
                return;
            }
            let data_dir = app_config_dir().display().to_string();
            let entry = entry.clone();
            let dropdown = dropdown.clone();
            let suggestions = suggestions.clone();
            let add_btn = add_btn.clone();
            let model = Rc::clone(&model);
            let id = id.clone();
            let generation = Rc::clone(&generation);
            glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
                if generation.get() != next_gen {
                    return;
                }
                glib::spawn_future_local(async move {
                    let payload = gtk::gio::spawn_blocking(move || {
                        iris_drive_app_core::search_share_people_json(&data_dir, &query, 6)
                    })
                    .await;
                    if generation.get() != next_gen {
                        return;
                    }
                    while let Some(child) = suggestions.first_child() {
                        suggestions.remove(&child);
                    }
                    let contacts: Vec<RankedShareContact> = payload
                        .ok()
                        .and_then(|value| value.get("contacts").cloned())
                        .and_then(|value| serde_json::from_value(value).ok())
                        .unwrap_or_default();
                    if contacts.is_empty() {
                        suggestions.set_visible(false);
                        return;
                    }
                    for contact in contacts {
                        let subtitle = contact_subtitle(&contact);
                        let label = format!("{} — {}", contact.display_name, subtitle);
                        let row_btn = gtk::Button::with_label(&label);
                        row_btn.set_has_frame(false);
                        let model = Rc::clone(&model);
                        let id = id.clone();
                        let entry = entry.clone();
                        let dropdown = dropdown.clone();
                        let suggestions_for_click = suggestions.clone();
                        let add_btn = add_btn.clone();
                        let npub = contact.npub;
                        let name = contact.display_name;
                        row_btn.connect_clicked(move |_| {
                            let role = if dropdown.selected() == 1 {
                                "reader"
                            } else {
                                "editor"
                            };
                            dispatch_add_person(
                                Rc::clone(&model),
                                id.clone(),
                                npub.clone(),
                                role,
                                name.clone(),
                                entry.clone(),
                                suggestions_for_click.clone(),
                                add_btn.clone(),
                            );
                        });
                        suggestions.append(&row_btn);
                    }
                    suggestions.set_visible(true);
                });
            });
        });
    }

    person_row.append(&person_entry);
    person_row.append(&role_dropdown);
    person_row.append(&add_person_btn);
    body.append(&person_row);
    body.append(&suggestions_box);
}
