use std::collections::{BTreeMap, BTreeSet};

use crate::graph::{Graph, GraphError, Node, NodeId, PortRef};
use crate::kind::{GraphKind, PortDecl};

#[derive(Debug, Clone)]
pub struct Subgraph {
    pub graph: Graph,
    pub inputs: Vec<(PortDecl, Vec<PortRef>)>,
    pub outputs: Vec<(PortDecl, PortRef)>,
}

impl Subgraph {
    pub(crate) fn validate(&self, kind: &GraphKind) -> Result<(), GraphError> {
        if *self.graph.kind != *kind {
            return Err(GraphError::KindMismatch { expected: kind.id.clone(), found: self.graph.kind.id.clone() });
        }
        let mut taken = BTreeSet::new();
        for (decl, targets) in &self.inputs {
            for target in targets {
                let port = self.graph.input_decl(*target).map_err(|_| GraphError::NoSuchPort(*target))?;
                if self.graph.edges.contains_key(target) || !taken.insert(*target) {
                    return Err(GraphError::InputTaken(*target));
                }
                if !kind.connects(&decl.ty, &port.ty) {
                    return Err(GraphError::TypeMismatch { from: decl.ty.clone(), to: port.ty.clone() });
                }
            }
        }
        for (decl, source) in &self.outputs {
            let port = self.graph.output_decl(*source).map_err(|_| GraphError::NoSuchPort(*source))?;
            if !kind.connects(&port.ty, &decl.ty) {
                return Err(GraphError::TypeMismatch { from: port.ty.clone(), to: decl.ty.clone() });
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Expanded {
    pub(crate) graph: Graph,
    pub(crate) paths: BTreeMap<NodeId, Vec<NodeId>>,
    pub(crate) exports: BTreeMap<Vec<NodeId>, Vec<PortRef>>,
}

impl Expanded {
    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    pub fn path(&self, id: NodeId) -> Option<&[NodeId]> {
        self.paths.get(&id).map(Vec::as_slice)
    }
}

impl Graph {
    pub fn expand(&self) -> Expanded {
        let mut flat = Expanded { graph: Graph::new(self.kind.clone()), paths: BTreeMap::new(), exports: BTreeMap::new() };
        inline(&mut flat, self, &[]);
        flat.graph.flat_len = flat.graph.nodes.len();
        flat
    }
}

enum Mapped {
    Op(NodeId),
    Sub { inputs: Vec<Vec<PortRef>>, outputs: Vec<PortRef> },
}

fn inline(flat: &mut Expanded, graph: &Graph, prefix: &[NodeId]) -> BTreeMap<NodeId, Mapped> {
    let mut map = BTreeMap::new();
    for (id, node) in &graph.nodes {
        let mut path = prefix.to_vec();
        path.push(*id);
        let mapped = match node {
            Node::Op(op) => {
                let flat_id = NodeId(flat.graph.next);
                flat.graph.next += 1;
                flat.graph.nodes.insert(flat_id, Node::Op(op.clone()));
                flat.paths.insert(flat_id, path);
                Mapped::Op(flat_id)
            }
            Node::Subgraph(sub) => {
                let inner = inline(flat, &sub.graph, &path);
                let inputs = sub.inputs.iter().map(|(_, targets)| targets.iter().flat_map(|t| resolve_in(&inner, *t)).collect()).collect();
                let outputs: Vec<PortRef> = sub.outputs.iter().filter_map(|(_, source)| resolve_out(&inner, *source)).collect();
                flat.exports.insert(path, outputs.clone());
                Mapped::Sub { inputs, outputs }
            }
        };
        map.insert(*id, mapped);
    }
    for (to, from) in &graph.edges {
        let Some(source) = resolve_out(&map, *from) else { continue };
        for target in resolve_in(&map, *to) {
            flat.graph.edges.insert(target, source);
        }
    }
    map
}

fn resolve_in(map: &BTreeMap<NodeId, Mapped>, port: PortRef) -> Vec<PortRef> {
    match map.get(&port.node) {
        Some(Mapped::Op(id)) => vec![PortRef { node: *id, port: port.port }],
        Some(Mapped::Sub { inputs, .. }) => inputs.get(port.port as usize).cloned().unwrap_or_default(),
        None => Vec::new(),
    }
}

fn resolve_out(map: &BTreeMap<NodeId, Mapped>, port: PortRef) -> Option<PortRef> {
    match map.get(&port.node)? {
        Mapped::Op(id) => Some(PortRef { node: *id, port: port.port }),
        Mapped::Sub { outputs, .. } => outputs.get(port.port as usize).copied(),
    }
}
