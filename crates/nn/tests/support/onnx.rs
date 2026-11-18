pub enum Attr {
    Int(i64),
    Ints(Vec<i64>),
    Float(f32),
    Str(&'static str),
}

#[derive(Default)]
pub struct Graph {
    nodes: Vec<Vec<u8>>,
    initializers: Vec<Vec<u8>>,
    inputs: Vec<Vec<u8>>,
    outputs: Vec<Vec<u8>>,
}

fn varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn key(out: &mut Vec<u8>, field: u64, wire: u64) {
    varint(out, (field << 3) | wire);
}

fn int(out: &mut Vec<u8>, field: u64, value: i64) {
    key(out, field, 0);
    varint(out, value as u64);
}

fn bytes(out: &mut Vec<u8>, field: u64, value: &[u8]) {
    key(out, field, 2);
    varint(out, value.len() as u64);
    out.extend_from_slice(value);
}

fn value_info(name: &str, dims: &[usize]) -> Vec<u8> {
    let mut shape = Vec::new();
    for d in dims {
        let mut dim = Vec::new();
        int(&mut dim, 1, *d as i64);
        bytes(&mut shape, 1, &dim);
    }
    let mut tensor = Vec::new();
    int(&mut tensor, 1, 1);
    bytes(&mut tensor, 2, &shape);
    let mut ty = Vec::new();
    bytes(&mut ty, 1, &tensor);
    let mut info = Vec::new();
    bytes(&mut info, 1, name.as_bytes());
    bytes(&mut info, 2, &ty);
    info
}

fn tensor(name: &str, dims: &[usize], data_type: i64, raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for d in dims {
        int(&mut out, 1, *d as i64);
    }
    int(&mut out, 2, data_type);
    bytes(&mut out, 8, name.as_bytes());
    bytes(&mut out, 9, raw);
    out
}

impl Graph {
    pub fn input(&mut self, name: &str, dims: &[usize]) {
        self.inputs.push(value_info(name, dims));
    }

    pub fn output(&mut self, name: &str, dims: &[usize]) {
        self.outputs.push(value_info(name, dims));
    }

    pub fn init_f32(&mut self, name: &str, dims: &[usize], values: &[f32]) {
        let raw: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.initializers.push(tensor(name, dims, 1, &raw));
    }

    pub fn init_i64(&mut self, name: &str, dims: &[usize], values: &[i64]) {
        let raw: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.initializers.push(tensor(name, dims, 7, &raw));
    }

    pub fn node(&mut self, op: &str, inputs: &[&str], outputs: &[&str], attrs: Vec<(&str, Attr)>) {
        let mut node = Vec::new();
        for i in inputs {
            bytes(&mut node, 1, i.as_bytes());
        }
        for o in outputs {
            bytes(&mut node, 2, o.as_bytes());
        }
        bytes(&mut node, 3, format!("n{}", self.nodes.len()).as_bytes());
        bytes(&mut node, 4, op.as_bytes());
        for (name, attr) in attrs {
            let mut a = Vec::new();
            bytes(&mut a, 1, name.as_bytes());
            match attr {
                Attr::Float(f) => {
                    key(&mut a, 2, 5);
                    a.extend_from_slice(&f.to_le_bytes());
                    int(&mut a, 20, 1);
                }
                Attr::Int(i) => {
                    int(&mut a, 3, i);
                    int(&mut a, 20, 2);
                }
                Attr::Str(s) => {
                    bytes(&mut a, 4, s.as_bytes());
                    int(&mut a, 20, 3);
                }
                Attr::Ints(list) => {
                    for i in list {
                        int(&mut a, 8, i);
                    }
                    int(&mut a, 20, 7);
                }
            }
            bytes(&mut node, 5, &a);
        }
        self.nodes.push(node);
    }

    pub fn model(&self) -> Vec<u8> {
        let mut graph = Vec::new();
        for n in &self.nodes {
            bytes(&mut graph, 1, n);
        }
        bytes(&mut graph, 2, b"fixture");
        for t in &self.initializers {
            bytes(&mut graph, 5, t);
        }
        for i in &self.inputs {
            bytes(&mut graph, 11, i);
        }
        for o in &self.outputs {
            bytes(&mut graph, 12, o);
        }
        let mut opset = Vec::new();
        bytes(&mut opset, 1, b"");
        int(&mut opset, 2, 17);
        let mut model = Vec::new();
        int(&mut model, 1, 8);
        bytes(&mut model, 2, b"craft-nn-tests");
        bytes(&mut model, 7, &graph);
        bytes(&mut model, 8, &opset);
        model
    }
}
