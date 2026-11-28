//! `katydid inspect`: what an image is and how much it can hold.

use katydid_core::files;

use crate::args::InspectArgs;
use crate::output;

pub fn run(args: InspectArgs) -> Result<(), String> {
    let info = files::inspect_file(&args.image).map_err(|e| e.to_string())?;
    output::inspected(&info, args.json);
    Ok(())
}
