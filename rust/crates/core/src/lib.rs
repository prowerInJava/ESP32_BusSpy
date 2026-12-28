//! BusSpyTool 上位机核心库：协议、链路、数据库、缓冲与回放。
//!
//! 与界面完全解耦，CLI 与 GUI 共用。

pub mod arxml;
pub mod bstp;
pub mod codec;
pub mod database;
pub mod dbc;
pub mod dbc_align;
pub mod dbcache;
pub mod device;
pub mod e2e;
pub mod e2e_config;
pub mod kcd;
pub mod logfile;
pub mod meta;
pub mod mock;
pub mod project;
pub mod sym;
pub mod tracebuf;
pub mod transport;
