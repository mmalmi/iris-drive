use anyhow::Result;
use iris_drive_app_core::app_data::{Adopted, adopt};
use serde_json::json;

use crate::commands::AppDataCmd;

pub(crate) fn cmd_app_data(command: AppDataCmd) -> Result<()> {
    match command {
        AppDataCmd::Adopt { from, to, json } => {
            let outcome = adopt(&from, &to, crate::service::retire_service)?;
            let (status, files) = match outcome {
                Adopted::Current => ("current", 0),
                Adopted::NothingToAdopt => ("nothing_to_adopt", 0),
                Adopted::Copied { files } => ("adopted", files),
            };
            if json {
                println!("{}", json!({ "status": status, "files": files }));
            } else {
                println!("{status}");
            }
            Ok(())
        }
    }
}
