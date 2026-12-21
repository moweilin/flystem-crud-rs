pub mod entity;

#[allow(dead_code, unused_imports)]
pub mod crud {
    include!(concat!(env!("OUT_DIR"), "/flystem_crud_entry.rs"));
}
