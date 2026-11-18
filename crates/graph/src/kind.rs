use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortDecl {
    pub name: String,
    pub ty: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeType {
    pub id: String,
    pub inputs: Vec<PortDecl>,
    pub outputs: Vec<PortDecl>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GraphKind {
    pub id: String,
    pub node_types: BTreeMap<String, NodeType>,
    pub conversions: BTreeSet<(String, String)>,
}

impl GraphKind {
    pub fn node_type(&self, id: &str) -> Option<&NodeType> {
        self.node_types.get(id)
    }

    pub fn connects(&self, from: &str, to: &str) -> bool {
        from == to || self.conversions.contains(&(from.to_owned(), to.to_owned()))
    }
}
