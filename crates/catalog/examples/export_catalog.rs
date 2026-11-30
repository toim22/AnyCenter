//! Writes the compiled-in catalog as `catalog.json` (the remote catalog AnyCenter reads from
//! the repository's main branch). Run from the workspace root:
//!
//! ```text
//! cargo run -p anycenter_catalog --example export_catalog > catalog.json
//! ```
//! Then edit `notices`, add apps or renames, and push: running launchers pick it up on their
//! next check without a new release.

use anycenter_catalog::{builtin_catalog, RemoteCatalog};

fn main() {
    let catalog = RemoteCatalog { schema: 1, apps: builtin_catalog(), app_renames: Vec::new(), notices: Vec::new() };
    println!("{}", serde_json::to_string_pretty(&catalog).expect("serializable catalog"));
}
