//! This machine's Steam install, as the tests and tools find it ([`crate::install`]).

use crate::install::{layout, steam};

#[test]
fn this_machines_steam_install_is_found() {
	let mut looked = Vec::new();
	let Some(data) = steam::data_dirs(None, &mut looked).into_iter().next() else {
		return crate::harness::skip(format!("no Steam install of Battle Brothers on this machine: {looked:?}"));
	};
	assert!(layout::is_data_dir(&data), "{}", data.display());
	assert!(data.ends_with("data"), "{}", data.display());
}
