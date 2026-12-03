use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use iris_drive_core::link_shares::{
    LinkAccess, LinkShareStore, link_share_url, publish_read_only_copy_link, set_link_access,
};
use iris_drive_core::remote_link::{
    collect_remote_link_files, inspect_remote_link, materialize_remote_link_file,
};
use iris_drive_core::share_person::add_person_to_share;
use serde_json::json;

use crate::commands::LinkAccessCmd;

const CLI_REMOTE_TIMEOUT: Duration = Duration::from_secs(15);

fn run_async<F, T>(future: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?
        .block_on(future)
}

pub(crate) fn cmd_shares_link_access(config_dir: &Path, command: LinkAccessCmd) -> Result<()> {
    match command {
        LinkAccessCmd::Set { path, access } => {
            let access = LinkAccess::parse(&access)?;
            let record = run_async(set_link_access(config_dir, &path, access))
                .context("setting link access")?;
            let url = record.as_ref().and_then(|r| link_share_url(r, &[]));
            println!(
                "{}",
                json!({
                    "path": path,
                    "access": access.as_str(),
                    "url": url,
                    "record": record,
                })
            );
            Ok(())
        }
        LinkAccessCmd::List => {
            let store = LinkShareStore::load(config_dir).context("loading link shares")?;
            let items: Vec<_> = store
                .records
                .iter()
                .map(|record| {
                    json!({
                        "profile": record.profile,
                        "path": record.path,
                        "share": record.share,
                        "file": record.file,
                        "npub": record.npub,
                        "tree": record.tree,
                        "access": record.access.as_str(),
                        "url": link_share_url(record, &[]),
                        "at": record.at,
                    })
                })
                .collect();
            println!("{}", json!({ "links": items }));
            Ok(())
        }
    }
}

pub(crate) fn cmd_shares_copy_link(config_dir: &Path, path: &str) -> Result<()> {
    let url = run_async(publish_read_only_copy_link(config_dir, path))
        .context("creating read-only copy link")?;
    println!("{}", json!({ "path": path, "url": url }));
    Ok(())
}

pub(crate) fn cmd_shares_add_person(
    config_dir: &Path,
    share_id: &str,
    pubkey: &str,
    role: &str,
    display_name: Option<String>,
) -> Result<()> {
    let share_id = share_id
        .parse::<iris_drive_core::NostrIdentityId>()
        .context("parsing share id")?;
    let role = match role.trim().to_ascii_lowercase().as_str() {
        "reader" | "viewer" => iris_drive_core::ShareRole::Reader,
        "editor" => iris_drive_core::ShareRole::Editor,
        "admin" => iris_drive_core::ShareRole::Admin,
        other => anyhow::bail!("invalid share role: {other}"),
    };
    let resolved = run_async(add_person_to_share(
        config_dir,
        share_id,
        pubkey,
        role,
        display_name,
        CLI_REMOTE_TIMEOUT,
    ))
    .context("adding person to shared folder")?;
    println!(
        "{}",
        json!({
            "share_id": share_id.to_string(),
            "profile_id": resolved.profile_id.to_string(),
            "representative_npub": resolved.representative_npub,
            "display_name": resolved.display_name,
            "role": role.as_str(),
            "device_count": resolved.app_pubkeys.len(),
        })
    );
    Ok(())
}

pub(crate) fn cmd_shares_open_link(
    config_dir: &Path,
    link: &str,
    subpath: &str,
    download_to: Option<&Path>,
    save: bool,
) -> Result<()> {
    if let Some(output) = download_to {
        let out = run_async(materialize_remote_link_file(
            config_dir,
            link,
            subpath,
            output,
            CLI_REMOTE_TIMEOUT,
        ))
        .context("downloading file from link")?;
        println!("{}", serde_json::to_string(&out)?);
        return Ok(());
    }
    if save {
        let (name, is_dir, files) = run_async(collect_remote_link_files(
            config_dir,
            link,
            subpath,
            CLI_REMOTE_TIMEOUT,
        ))
        .context("fetching remote link to save")?;
        println!(
            "{}",
            json!({
                "name": name,
                "kind": if is_dir { "directory" } else { "file" },
                "file_count": files.len(),
            })
        );
        return Ok(());
    }
    let view = run_async(inspect_remote_link(
        config_dir,
        link,
        subpath,
        CLI_REMOTE_TIMEOUT,
    ))
    .context("opening remote link")?;
    println!("{}", serde_json::to_string(&view)?);
    Ok(())
}
