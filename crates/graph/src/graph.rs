use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::kind::{GraphKind, PortDecl};
use crate::subgraph::Subgraph;
use crate::{MAX_DEPTH, MAX_NODES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PortRef {
    pub node: NodeId,
    pub port: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub from: PortRef,
    pub to: PortRef,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Op {
    pub ty: String,
    pub params: Vec<u8>,
}

#[derive(Debug, Clone)]
pub enum Node {
    Op(Op),
    Subgraph(Arc<Subgraph>),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphError {
    #[error("unknown node type {0:?}")]
    UnknownNodeType(String),
    #[error("unknown node {0:?}")]
    UnknownNode(NodeId),
    #[error("no such port {0:?}")]
    NoSuchPort(PortRef),
    #[error("cannot connect {from:?} to {to:?}")]
    TypeMismatch { from: String, to: String },
    #[error("the edge would make a cycle")]
    Cycle,
    #[error("input {0:?} is already taken")]
    InputTaken(PortRef),
    #[error("graph kind {found:?} does not match {expected:?}")]
    KindMismatch { expected: String, found: String },
    #[error("subgraphs nest deeper than the limit")]
    TooDeep,
    #[error("the graph has more nodes than the limit")]
    TooLarge,
}

#[derive(Debug, Clone)]
pub struct Graph {
    pub(crate) kind: Arc<GraphKind>,
    pub(crate) nodes: BTreeMap<NodeId, Node>,
    pub(crate) edges: BTreeMap<PortRef, PortRef>,
    pub(crate) next: u32,
    pub(crate) flat_len: usize,
    pub(crate) depth: usize,
}

impl Graph {
    pub fn new(kind: Arc<GraphKind>) -> Self {
        Self { kind, nodes: BTreeMap::new(), edges: BTreeMap::new(), next: 0, flat_len: 0, depth: 0 }
    }

    pub fn kind(&self) -> &Arc<GraphKind> {
        &self.kind
    }

    pub fn add(&mut self, op: Op) -> Result<NodeId, GraphError> {
        if self.kind.node_type(&op.ty).is_none() {
            return Err(GraphError::UnknownNodeType(op.ty));
        }
        self.insert(Node::Op(op), 1, 0)
    }

    pub fn add_subgraph(&mut self, sub: Subgraph) -> Result<NodeId, GraphError> {
        sub.validate(&self.kind)?;
        let depth = sub.graph.depth + 1;
        if depth > MAX_DEPTH {
            return Err(GraphError::TooDeep);
        }
        let len = sub.graph.flat_len;
        self.insert(Node::Subgraph(Arc::new(sub)), len, depth)
    }

    fn insert(&mut self, node: Node, len: usize, depth: usize) -> Result<NodeId, GraphError> {
        let flat_len = self.flat_len.checked_add(len).filter(|n| *n <= MAX_NODES).ok_or(GraphError::TooLarge)?;
        let next = self.next.checked_add(1).ok_or(GraphError::TooLarge)?;
        let id = NodeId(self.next);
        self.nodes.insert(id, node);
        self.next = next;
        self.flat_len = flat_len;
        self.depth = self.depth.max(depth);
        Ok(id)
    }

    pub fn remove(&mut self, id: NodeId) -> Result<Node, GraphError> {
        let node = self.nodes.remove(&id).ok_or(GraphError::UnknownNode(id))?;
        self.edges.retain(|to, from| to.node != id && from.node != id);
        self.flat_len -= flat_len(&node);
        self.depth = self.nodes.values().map(node_depth).max().unwrap_or(0);
        Ok(node)
    }

    pub fn set_params(&mut self, id: NodeId, params: Vec<u8>) -> Result<(), GraphError> {
        match self.nodes.get_mut(&id) {
            Some(Node::Op(op)) => {
                op.params = params;
                Ok(())
            }
            Some(Node::Subgraph(_)) => Err(GraphError::UnknownNodeType("subgraph".into())),
            None => Err(GraphError::UnknownNode(id)),
        }
    }

    pub fn connect(&mut self, from: PortRef, to: PortRef) -> Result<Option<Edge>, GraphError> {
        let out = self.output_decl(from)?;
        let inp = self.input_decl(to)?;
        if !self.kind.connects(&out.ty, &inp.ty) {
            return Err(GraphError::TypeMismatch { from: out.ty.clone(), to: inp.ty.clone() });
        }
        if from.node == to.node || self.downstream(to.node).contains(&from.node) {
            return Err(GraphError::Cycle);
        }
        Ok(self.edges.insert(to, from).map(|old| Edge { from: old, to }))
    }

    pub fn disconnect(&mut self, to: PortRef) -> Option<Edge> {
        self.edges.remove(&to).map(|from| Edge { from, to })
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.nodes.iter().map(|(id, node)| (*id, node))
    }

    pub fn edges(&self) -> impl Iterator<Item = Edge> + '_ {
        self.edges.iter().map(|(to, from)| Edge { from: *from, to: *to })
    }

    pub fn inputs(&self, id: NodeId) -> Vec<&PortDecl> {
        match self.nodes.get(&id) {
            Some(Node::Op(op)) => self.kind.node_type(&op.ty).map(|t| t.inputs.iter().collect()).unwrap_or_default(),
            Some(Node::Subgraph(sub)) => sub.inputs.iter().map(|(decl, _)| decl).collect(),
            None => Vec::new(),
        }
    }

    pub fn outputs(&self, id: NodeId) -> Vec<&PortDecl> {
        match self.nodes.get(&id) {
            Some(Node::Op(op)) => self.kind.node_type(&op.ty).map(|t| t.outputs.iter().collect()).unwrap_or_default(),
            Some(Node::Subgraph(sub)) => sub.outputs.iter().map(|(decl, _)| decl).collect(),
            None => Vec::new(),
        }
    }

    pub(crate) fn input_decl(&self, port: PortRef) -> Result<&PortDecl, GraphError> {
        self.port_decl(port, self.inputs(port.node))
    }

    pub(crate) fn output_decl(&self, port: PortRef) -> Result<&PortDecl, GraphError> {
        self.port_decl(port, self.outputs(port.node))
    }

    fn port_decl<'a>(&self, port: PortRef, decls: Vec<&'a PortDecl>) -> Result<&'a PortDecl, GraphError> {
        if !self.nodes.contains_key(&port.node) {
            return Err(GraphError::UnknownNode(port.node));
        }
        decls.get(port.port as usize).copied().ok_or(GraphError::NoSuchPort(port))
    }

    pub fn topo_order(&self) -> Vec<NodeId> {
        let mut indegree: BTreeMap<NodeId, usize> = self.nodes.keys().map(|id| (*id, 0)).collect();
        for to in self.edges.keys() {
            if let Some(n) = indegree.get_mut(&to.node) {
                *n += 1;
            }
        }
        let next = self.successors();
        let mut ready: BTreeSet<NodeId> = indegree.iter().filter(|(_, n)| **n == 0).map(|(id, _)| *id).collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(id) = ready.pop_first() {
            order.push(id);
            for succ in next.get(&id).into_iter().flatten() {
                if let Some(n) = indegree.get_mut(succ) {
                    *n -= 1;
                    if *n == 0 {
                        ready.insert(*succ);
                    }
                }
            }
        }
        order
    }

    pub fn downstream(&self, id: NodeId) -> BTreeSet<NodeId> {
        let next = self.successors();
        let mut seen = BTreeSet::new();
        let mut stack = vec![id];
        while let Some(at) = stack.pop() {
            for succ in next.get(&at).into_iter().flatten() {
                if seen.insert(*succ) {
                    stack.push(*succ);
                }
            }
        }
        seen
    }

    fn successors(&self) -> BTreeMap<NodeId, Vec<NodeId>> {
        let mut next: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for (to, from) in &self.edges {
            next.entry(from.node).or_default().push(to.node);
        }
        next
    }
}

fn flat_len(node: &Node) -> usize {
    match node {
        Node::Op(_) => 1,
        Node::Subgraph(sub) => sub.graph.flat_len,
    }
}

fn node_depth(node: &Node) -> usize {
    match node {
        Node::Op(_) => 0,
        Node::Subgraph(sub) => sub.graph.depth + 1,
    }
}

#[cfg(test)]
mod tests;
