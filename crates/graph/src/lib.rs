#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod cache;
mod cook;
mod graph;
mod kind;
mod subgraph;

pub use cache::Outputs;
pub use cook::{CancelToken, Cooked, Evaluate, NodeError, Scheduler};
pub use graph::{Edge, Graph, GraphError, Node, NodeId, Op, PortRef};
pub use kind::{GraphKind, NodeType, PortDecl};
pub use subgraph::{Expanded, Subgraph};

pub const MAX_DEPTH: usize = 8;
pub const MAX_NODES: usize = 65_536;
