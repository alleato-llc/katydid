//! `katydid remove`: destroy the note in an image, to a copy or in place.

use katydid_core::files::{self, RemoveForm, RemoveTarget};

use crate::args::RemoveArgs;
use crate::output;
use crate::password::{self, Prompt};

pub fn run(args: RemoveArgs) -> Result<(), String> {
    let target = if args.in_place {
        RemoveTarget::InPlace
    } else {
        // No --out means a copy under the default name: the safe choice is
        // the one you get without asking.
        RemoveTarget::SaveAs(
            args.out
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
    };
    let request = RemoveForm {
        image: args.image.to_string_lossy().into_owned(),
        target,
        password: password::resolve(&args.password, Prompt::Existing)?,
        quality: args.quality,
        overwrite: args.force,
    }
    .plan()
    .map_err(|e| e.to_string())?;
    let report = files::remove_file(&request).map_err(|e| e.to_string())?;
    output::removed(&report, &request.output, request.in_place, args.json);
    Ok(())
}
