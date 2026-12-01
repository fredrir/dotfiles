#![forbid(unsafe_code)]

pub mod canonicalize;
pub mod config;
pub mod engine;
pub mod extract;
pub mod matcher;
mod merge;
pub mod order;
pub mod project;
pub mod sorter;

pub use config::{Config, Mode, OrderSource, Version};
pub use order::{OrderTable, Sorter};
pub use sorter::{sort_class_list, split_classes};
