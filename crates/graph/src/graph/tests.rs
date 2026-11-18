use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::{
    CancelToken, Cooked, Evaluate, Graph, GraphError, GraphKind, Node, NodeError, NodeId, NodeType, Op, PortDecl, PortRef, Scheduler, Subgraph,
};

fn port(ty: &str) -> PortDecl {
    PortDecl { name: "v".into(), ty: ty.into(), required: true }
}

fn kind() -> Arc<GraphKind> {
    let types = [("const", 0, "num"), ("add", 1, "num"), ("stop", 1, "num"), ("fail", 1, "num"), ("slow", 0, "num"), ("show", 1, "text")];
    let node_types: BTreeMap<String, NodeType> = types
        .iter()
        .map(|(id, ins, in_ty)| {
            let inputs = (0..*ins).map(|_| port(in_ty)).collect();
            (id.to_string(), NodeType { id: id.to_string(), inputs, outputs: vec![port("num")] })
        })
        .collect();
    Arc::new(GraphKind { id: "arith".into(), node_types, conversions: BTreeSet::new() })
}

fn op(ty: &str, value: i64) -> Op {
    Op { ty: ty.into(), params: value.to_le_bytes().to_vec() }
}

fn out(node: NodeId) -> PortRef {
    PortRef { node, port: 0 }
}

fn inp(node: NodeId) -> PortRef {
    PortRef { node, port: 0 }
}

#[derive(Default)]
struct Arith {
    calls: AtomicUsize,
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
}

impl Arith {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Evaluate for Arith {
    type Value = i64;

    fn evaluate(&self, op: &Op, inputs: &[Option<Arc<i64>>], cancel: &CancelToken) -> Result<Vec<i64>, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let param = i64::from_le_bytes(op.params.as_slice().try_into().map_err(|_| "params".to_string())?);
        let input = inputs.first().cloned().flatten().map_or(0, |v| *v);
        match op.ty.as_str() {
            "const" => Ok(vec![param]),
            "add" => Ok(vec![input + param]),
            "stop" => {
                cancel.cancel();
                Ok(vec![input])
            }
            "slow" => {
                let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_in_flight.fetch_max(now, Ordering::SeqCst);
                let start = Instant::now();
                while self.max_in_flight.load(Ordering::SeqCst) < 2 && start.elapsed() < Duration::from_secs(2) {
                    self.max_in_flight.fetch_max(self.in_flight.load(Ordering::SeqCst), Ordering::SeqCst);
                    std::hint::spin_loop();
                }
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                Ok(vec![param])
            }
            _ => Err("boom".into()),
        }
    }

    fn conforms(&self, _value: &i64, ty: &str) -> bool {
        ty == "num"
    }

    fn bytes(&self, _value: &i64) -> usize {
        8
    }
}

fn num(cooked: &Cooked<i64>, path: &[NodeId]) -> Option<i64> {
    cooked.output(path, 0).map(|v| **v)
}

fn chain(g: &mut Graph, ops: Vec<Op>) -> Result<Vec<NodeId>, GraphError> {
    let mut ids: Vec<NodeId> = Vec::new();
    for op in ops {
        let id = g.add(op)?;
        if let Some(prev) = ids.last() {
            g.connect(out(*prev), inp(id))?;
        }
        ids.push(id);
    }
    Ok(ids)
}

#[test]
fn cycle_refused() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    let [a, b, c] = chain(&mut g, vec![op("const", 1), op("add", 1), op("add", 1)])?[..] else { panic!("three nodes") };
    assert_eq!(g.connect(out(c), inp(b)), Err(GraphError::Cycle));
    assert_eq!(g.connect(out(b), inp(b)), Err(GraphError::Cycle));
    assert_eq!(g.edges().count(), 2);
    assert_eq!(g.topo_order(), vec![a, b, c]);
    Ok(())
}

#[test]
fn dirty_propagates_only_downstream() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    let [_, b, c] = chain(&mut g, vec![op("const", 1), op("add", 1), op("add", 1)])?[..] else { panic!("three nodes") };
    g.add(op("const", 5))?;
    let e = Arith::default();
    let mut s = Scheduler::new(1 << 20);
    assert_eq!(s.cook(&g, &e, None, &CancelToken::new()).evaluated, 4);
    g.set_params(b, 10i64.to_le_bytes().to_vec())?;
    assert_eq!(s.dirty(&g, &e), vec![b, c]);
    let cooked = s.cook(&g, &e, None, &CancelToken::new());
    assert_eq!(cooked.evaluated, 2);
    assert_eq!(num(&cooked, &[c]), Some(12));
    assert_eq!(s.dirty(&g, &e), vec![]);
    Ok(())
}

#[test]
fn cache_hit_skips_cook() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    let [_, b] = chain(&mut g, vec![op("const", 1), op("add", 1)])?[..] else { panic!("two nodes") };
    let e = Arith::default();
    let mut s = Scheduler::new(1 << 20);
    assert_eq!(s.cook(&g, &e, None, &CancelToken::new()).evaluated, 2);
    g.set_params(b, 2i64.to_le_bytes().to_vec())?;
    assert_eq!(num(&s.cook(&g, &e, None, &CancelToken::new()), &[b]), Some(3));
    g.set_params(b, 1i64.to_le_bytes().to_vec())?;
    let cooked = s.cook(&g, &e, None, &CancelToken::new());
    assert_eq!(cooked.evaluated, 0);
    assert_eq!(cooked.cache_hits, 1);
    assert_eq!(num(&cooked, &[b]), Some(2));
    assert_eq!(e.calls(), 3);
    Ok(())
}

#[test]
fn cancel_stops_cook() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    let ops = vec![op("const", 1), op("add", 1), op("stop", 0), op("add", 1), op("add", 1)];
    let [_, _, _, n3, n4] = chain(&mut g, ops)?[..] else { panic!("five nodes") };
    let e = Arith::default();
    let mut s = Scheduler::new(1 << 20);
    let cooked = s.cook(&g, &e, None, &CancelToken::new());
    assert!(cooked.cancelled);
    assert_eq!(cooked.evaluated, 3);
    assert_eq!(num(&cooked, &[n3]), None);
    let cooked = s.cook(&g, &e, None, &CancelToken::new());
    assert!(!cooked.cancelled);
    assert_eq!(cooked.evaluated, 2);
    assert_eq!(num(&cooked, &[n4]), Some(4));
    Ok(())
}

fn add_pair() -> Result<(Subgraph, NodeId), GraphError> {
    let mut inner = Graph::new(kind());
    let [i1, i2] = chain(&mut inner, vec![op("add", 1), op("add", 1)])?[..] else { panic!("two nodes") };
    Ok((Subgraph { graph: inner, inputs: vec![(port("num"), vec![inp(i1)])], outputs: vec![(port("num"), out(i2))] }, i2))
}

#[test]
fn subgraph_expands() -> Result<(), GraphError> {
    let (sub, i2) = add_pair()?;
    let mut g = Graph::new(kind());
    let c = g.add(op("const", 5))?;
    let s = g.add_subgraph(sub)?;
    let t = g.add(op("add", 0))?;
    g.connect(out(c), inp(s))?;
    g.connect(out(s), inp(t))?;
    let x = g.expand();
    assert_eq!(x.graph().nodes().count(), 4);
    assert!(x.graph().nodes().all(|(_, node)| matches!(node, Node::Op(_))));
    assert_eq!(x.path(NodeId(2)), Some(&[s, i2][..]));
    let cooked = Scheduler::new(1 << 20).cook(&g, &Arith::default(), None, &CancelToken::new());
    assert_eq!(num(&cooked, &[s]), Some(7));
    assert_eq!(num(&cooked, &[s, i2]), Some(7));
    assert_eq!(num(&cooked, &[t]), Some(7));
    Ok(())
}

#[test]
fn subgraph_interface_types_are_exact() -> Result<(), GraphError> {
    let mut converting = (*kind()).clone();
    converting.conversions.insert(("num".into(), "text".into()));
    let converting = Arc::new(converting);
    let mut inner = Graph::new(converting.clone());
    let show = inner.add(op("show", 0))?;
    let mut g = Graph::new(converting.clone());
    let refused_input = Subgraph { graph: inner.clone(), inputs: vec![(port("num"), vec![inp(show)])], outputs: vec![] };
    assert_eq!(g.add_subgraph(refused_input).map(|_| ()), Err(GraphError::TypeMismatch { from: "num".into(), to: "text".into() }));
    let refused_output = Subgraph { graph: inner.clone(), inputs: vec![], outputs: vec![(port("text"), out(show))] };
    assert_eq!(g.add_subgraph(refused_output).map(|_| ()), Err(GraphError::TypeMismatch { from: "num".into(), to: "text".into() }));
    let exact = Subgraph { graph: inner, inputs: vec![(port("text"), vec![inp(show)])], outputs: vec![(port("num"), out(show))] };
    let s = g.add_subgraph(exact)?;
    let c = g.add(op("const", 1))?;
    g.connect(out(c), inp(s))?;
    assert_eq!(g.nodes().count(), 2);
    Ok(())
}

#[test]
fn nesting_beyond_max_depth_refused() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    g.add(op("add", 1))?;
    for _ in 0..8 {
        let mut outer = Graph::new(kind());
        outer.add_subgraph(Subgraph { graph: g, inputs: vec![], outputs: vec![] })?;
        g = outer;
    }
    let mut outer = Graph::new(kind());
    assert_eq!(outer.add_subgraph(Subgraph { graph: g, inputs: vec![], outputs: vec![] }), Err(GraphError::TooDeep));
    Ok(())
}

#[test]
fn type_mismatch_refused() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    let a = g.add(op("const", 1))?;
    let b = g.add(op("show", 0))?;
    assert_eq!(g.connect(out(a), inp(b)), Err(GraphError::TypeMismatch { from: "num".into(), to: "text".into() }));
    assert_eq!(g.edges().count(), 0);
    Ok(())
}

#[test]
fn failure_blocks_downstream() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    let [_, f, a] = chain(&mut g, vec![op("const", 1), op("fail", 0), op("add", 1)])?[..] else { panic!("three nodes") };
    let lone = g.add(op("add", 1))?;
    let cooked = Scheduler::new(1 << 20).cook(&g, &Arith::default(), None, &CancelToken::new());
    assert_eq!(cooked.results[&vec![f]], Err(NodeError::Failed("boom".into())));
    assert_eq!(cooked.results[&vec![a]], Err(NodeError::Upstream));
    assert_eq!(cooked.results[&vec![lone]], Err(NodeError::MissingInput(0)));
    Ok(())
}

#[test]
fn independent_nodes_cook_in_parallel() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    g.add(op("slow", 1))?;
    g.add(op("slow", 2))?;
    let e = Arith::default();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
    let cooked = pool.install(|| Scheduler::new(1 << 20).cook(&g, &e, None, &CancelToken::new()));
    assert_eq!(cooked.evaluated, 2);
    assert_eq!(e.max_in_flight.load(Ordering::SeqCst), 2);
    Ok(())
}

#[test]
fn only_cooks_ancestors() -> Result<(), GraphError> {
    let mut g = Graph::new(kind());
    let [_, b] = chain(&mut g, vec![op("const", 1), op("add", 1)])?[..] else { panic!("two nodes") };
    let c = g.add(op("const", 3))?;
    let cooked = Scheduler::new(1 << 20).cook(&g, &Arith::default(), Some(&[b]), &CancelToken::new());
    assert_eq!(cooked.evaluated, 2);
    assert_eq!(num(&cooked, &[b]), Some(2));
    assert_eq!(num(&cooked, &[c]), None);
    Ok(())
}
