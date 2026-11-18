use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::{IntoParallelIterator, ParallelIterator};

use crate::cache::{Cache, Key, Outputs};
use crate::graph::{Graph, Node, NodeId, Op, PortRef};
use crate::kind::NodeType;
use crate::subgraph::Expanded;

#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub trait Evaluate: Sync {
    type Value: Send + Sync;

    fn evaluate(&self, op: &Op, inputs: &[Option<Arc<Self::Value>>], cancel: &CancelToken) -> Result<Vec<Self::Value>, String>;

    fn conforms(&self, value: &Self::Value, ty: &str) -> bool;

    fn bytes(&self, value: &Self::Value) -> usize;

    fn extra_key(&self, _op: &Op) -> Vec<u8> {
        Vec::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeError {
    Failed(String),
    MissingInput(u32),
    Upstream,
    Arity { expected: usize, got: usize },
    OutputType(u32),
}

type NodeResult<V> = Result<Outputs<V>, NodeError>;

#[derive(Debug)]
pub struct Cooked<V> {
    pub results: BTreeMap<Vec<NodeId>, NodeResult<V>>,
    pub evaluated: usize,
    pub cache_hits: usize,
    pub cancelled: bool,
}

impl<V> Cooked<V> {
    pub fn output(&self, path: &[NodeId], port: usize) -> Option<&Arc<V>> {
        self.results.get(path)?.as_ref().ok()?.get(port)
    }
}

pub struct Scheduler<V> {
    cache: Cache<V>,
    live: HashMap<Key, Outputs<V>>,
}

struct Run<V> {
    results: BTreeMap<NodeId, NodeResult<V>>,
    fresh: HashMap<Key, Outputs<V>>,
    evaluated: usize,
    cache_hits: usize,
}

struct Miss<'a, V> {
    id: NodeId,
    op: &'a Op,
    ty: &'a NodeType,
    inputs: Vec<Option<Arc<V>>>,
}

impl<V: Send + Sync> Scheduler<V> {
    pub fn new(cache_bytes: usize) -> Self {
        Self { cache: Cache::new(cache_bytes), live: HashMap::new() }
    }

    pub fn clear(&mut self) {
        self.cache.clear();
        self.live.clear();
    }

    pub fn dirty<E: Evaluate<Value = V>>(&self, graph: &Graph, eval: &E) -> Vec<NodeId> {
        let flat = graph.expand();
        let keys = keys(&flat.graph, &flat.graph.topo_order(), eval);
        let dirty: BTreeSet<NodeId> = keys
            .iter()
            .filter(|(_, key)| !self.live.contains_key(key))
            .filter_map(|(id, _)| flat.path(*id).and_then(|path| path.first().copied()))
            .collect();
        dirty.into_iter().collect()
    }

    pub fn cook<E: Evaluate<Value = V>>(&mut self, graph: &Graph, eval: &E, only: Option<&[NodeId]>, cancel: &CancelToken) -> Cooked<V> {
        let flat = graph.expand();
        let order = flat.graph.topo_order();
        let keys = keys(&flat.graph, &order, eval);
        let selected = select(&flat, only);
        let mut run = Run { results: BTreeMap::new(), fresh: HashMap::new(), evaluated: 0, cache_hits: 0 };
        for level in levels(&flat.graph, &order, &selected) {
            if cancel.is_cancelled() {
                break;
            }
            self.cook_level(&flat.graph, &level, &keys, eval, cancel, &mut run);
        }
        let cancelled = cancel.is_cancelled() && run.results.len() < selected.len();
        self.retire(&keys, &mut run.fresh, eval);
        let mut results: BTreeMap<Vec<NodeId>, NodeResult<V>> =
            run.results.iter().filter_map(|(id, result)| Some((flat.paths.get(id)?.clone(), result.clone()))).collect();
        for (path, exports) in &flat.exports {
            if let Some(result) = compose(exports, &run.results) {
                results.insert(path.clone(), result);
            }
        }
        Cooked { results, evaluated: run.evaluated, cache_hits: run.cache_hits, cancelled }
    }

    fn cook_level<E: Evaluate<Value = V>>(
        &mut self,
        graph: &Graph,
        level: &[NodeId],
        keys: &HashMap<NodeId, Key>,
        eval: &E,
        cancel: &CancelToken,
        run: &mut Run<V>,
    ) {
        let mut misses = Vec::new();
        for id in level {
            let (Some(Node::Op(op)), Some(key)) = (graph.nodes.get(id), keys.get(id)) else { continue };
            let Some(ty) = graph.kind.node_type(&op.ty) else { continue };
            let inputs = match gather(graph, *id, ty, &run.results) {
                Ok(inputs) => inputs,
                Err(error) => {
                    run.results.insert(*id, Err(error));
                    continue;
                }
            };
            if let Some(outputs) = run.fresh.get(key).or_else(|| self.live.get(key)).cloned() {
                run.results.insert(*id, Ok(outputs));
            } else if let Some(outputs) = self.cache.get(*key) {
                run.cache_hits += 1;
                run.fresh.insert(*key, outputs.clone());
                run.results.insert(*id, Ok(outputs));
            } else {
                misses.push(Miss { id: *id, op, ty, inputs });
            }
        }
        let done: Vec<(NodeId, Option<NodeResult<V>>)> = misses.into_par_iter().map(|miss| (miss.id, evaluate(eval, miss, cancel))).collect();
        for (id, result) in done {
            let Some(result) = result else { continue };
            run.evaluated += 1;
            if let (Ok(outputs), Some(key)) = (&result, keys.get(&id)) {
                run.fresh.insert(*key, outputs.clone());
            }
            run.results.insert(id, result);
        }
    }

    fn retire<E: Evaluate<Value = V>>(&mut self, keys: &HashMap<NodeId, Key>, fresh: &mut HashMap<Key, Outputs<V>>, eval: &E) {
        let mut live = HashMap::new();
        for key in keys.values() {
            if live.contains_key(key) {
                continue;
            }
            if let Some(outputs) = fresh.remove(key).or_else(|| self.live.remove(key)) {
                live.insert(*key, outputs);
            }
        }
        for (key, outputs) in std::mem::replace(&mut self.live, live) {
            let bytes = outputs.iter().fold(0usize, |sum, value| sum.saturating_add(eval.bytes(value)));
            self.cache.put(key, outputs, bytes);
        }
    }
}

fn evaluate<E: Evaluate>(eval: &E, miss: Miss<'_, E::Value>, cancel: &CancelToken) -> Option<NodeResult<E::Value>> {
    if cancel.is_cancelled() {
        return None;
    }
    match eval.evaluate(miss.op, &miss.inputs, cancel) {
        Err(_) if cancel.is_cancelled() => None,
        Err(message) => Some(Err(NodeError::Failed(message))),
        Ok(values) => Some(check(eval, miss.ty, values)),
    }
}

fn check<E: Evaluate>(eval: &E, ty: &NodeType, values: Vec<E::Value>) -> NodeResult<E::Value> {
    if values.len() != ty.outputs.len() {
        return Err(NodeError::Arity { expected: ty.outputs.len(), got: values.len() });
    }
    for ((port, value), decl) in (0u32..).zip(&values).zip(&ty.outputs) {
        if !eval.conforms(value, &decl.ty) {
            return Err(NodeError::OutputType(port));
        }
    }
    Ok(values.into_iter().map(Arc::new).collect())
}

fn gather<V>(graph: &Graph, id: NodeId, ty: &NodeType, results: &BTreeMap<NodeId, NodeResult<V>>) -> Result<Vec<Option<Arc<V>>>, NodeError> {
    let mut inputs = Vec::with_capacity(ty.inputs.len());
    for (port, decl) in (0u32..).zip(&ty.inputs) {
        match graph.edges.get(&PortRef { node: id, port }) {
            Some(from) => match results.get(&from.node) {
                Some(Ok(outputs)) => inputs.push(outputs.get(from.port as usize).cloned()),
                _ => return Err(NodeError::Upstream),
            },
            None if decl.required => return Err(NodeError::MissingInput(port)),
            None => inputs.push(None),
        }
    }
    Ok(inputs)
}

fn compose<V>(exports: &[PortRef], results: &BTreeMap<NodeId, NodeResult<V>>) -> Option<NodeResult<V>> {
    let mut values = Vec::with_capacity(exports.len());
    let mut failed = false;
    for export in exports {
        match results.get(&export.node)? {
            Ok(outputs) => values.push(outputs.get(export.port as usize)?.clone()),
            Err(_) => failed = true,
        }
    }
    Some(if failed { Err(NodeError::Upstream) } else { Ok(values.into()) })
}

fn keys<E: Evaluate>(graph: &Graph, order: &[NodeId], eval: &E) -> HashMap<NodeId, Key> {
    let mut keys = HashMap::with_capacity(order.len());
    for id in order {
        let Some(Node::Op(op)) = graph.nodes.get(id) else { continue };
        let mut hasher = blake3::Hasher::new();
        for field in [graph.kind.id.as_bytes(), op.ty.as_bytes(), &op.params, &eval.extra_key(op)] {
            hasher.update(&(field.len() as u64).to_le_bytes());
            hasher.update(field);
        }
        let arity = graph.kind.node_type(&op.ty).map_or(0, |ty| ty.inputs.len());
        for port in (0u32..).take(arity) {
            let source = graph.edges.get(&PortRef { node: *id, port }).and_then(|from| Some((keys.get(&from.node)?, from.port)));
            match source {
                Some((Key(bytes), from_port)) => {
                    hasher.update(&[1]);
                    hasher.update(bytes);
                    hasher.update(&from_port.to_le_bytes());
                }
                None => {
                    hasher.update(&[0]);
                }
            }
        }
        keys.insert(*id, Key(*hasher.finalize().as_bytes()));
    }
    keys
}

fn sources(graph: &Graph, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    graph.edges.range(PortRef { node: id, port: 0 }..=PortRef { node: id, port: u32::MAX }).map(|(_, from)| from.node)
}

fn select(flat: &Expanded, only: Option<&[NodeId]>) -> BTreeSet<NodeId> {
    let Some(only) = only else { return flat.graph.nodes.keys().copied().collect() };
    let mut stack: Vec<NodeId> =
        flat.paths.iter().filter(|(_, path)| path.first().is_some_and(|top| only.contains(top))).map(|(id, _)| *id).collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if seen.insert(id) {
            stack.extend(sources(&flat.graph, id));
        }
    }
    seen
}

fn levels(graph: &Graph, order: &[NodeId], selected: &BTreeSet<NodeId>) -> Vec<Vec<NodeId>> {
    let mut level_of: HashMap<NodeId, usize> = HashMap::new();
    let mut levels: Vec<Vec<NodeId>> = Vec::new();
    for id in order.iter().filter(|id| selected.contains(id)) {
        let level = sources(graph, *id).filter_map(|from| level_of.get(&from)).map(|l| l + 1).max().unwrap_or(0);
        level_of.insert(*id, level);
        if levels.len() <= level {
            levels.resize_with(level + 1, Vec::new);
        }
        if let Some(slot) = levels.get_mut(level) {
            slot.push(*id);
        }
    }
    levels
}
