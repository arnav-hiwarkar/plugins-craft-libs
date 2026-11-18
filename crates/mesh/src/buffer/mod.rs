use crate::{Error, Limits, Mat4, Mesh, Result, transform_point};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Semantic {
    Position,
    Normal,
    Tangent,
    TexCoord(u32),
    Color,
    Joints,
    Weights,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Float32x2,
    Float32x3,
    Float32x4,
    Uint16x4,
}

impl Format {
    pub const fn size(self) -> u32 {
        match self {
            Format::Float32x2 | Format::Uint16x4 => 8,
            Format::Float32x3 => 12,
            Format::Float32x4 => 16,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Attribute {
    pub semantic: Semantic,
    pub format: Format,
    pub offset: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Layout {
    pub stride: u32,
    pub attributes: Vec<Attribute>,
}

impl Layout {
    pub fn get(&self, semantic: Semantic) -> Option<&Attribute> {
        self.attributes.iter().find(|a| a.semantic == semantic)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IndexFormat {
    Uint16,
    Uint32,
}

impl IndexFormat {
    pub const fn size(self) -> u32 {
        match self {
            IndexFormat::Uint16 => 2,
            IndexFormat::Uint32 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Bounds {
    pub fn of(points: &[[f64; 3]]) -> Option<Bounds> {
        let (first, rest) = points.split_first()?;
        Some(rest.iter().fold(Bounds { min: *first, max: *first }, |b, p| b.union(Bounds { min: *p, max: *p })))
    }

    pub fn union(self, other: Bounds) -> Bounds {
        Bounds { min: std::array::from_fn(|i| self.min[i].min(other.min[i])), max: std::array::from_fn(|i| self.max[i].max(other.max[i])) }
    }

    pub fn transformed(&self, m: &Mat4) -> Bounds {
        let corners: [[f64; 3]; 8] = std::array::from_fn(|k| {
            let pick = |axis: usize| if k >> axis & 1 == 0 { self.min[axis] } else { self.max[axis] };
            transform_point(m, [pick(0), pick(1), pick(2)])
        });
        Bounds::of(&corners).unwrap_or(*self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Draw {
    pub first_index: u32,
    pub index_count: u32,
    pub material: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshBuffers {
    layout: Layout,
    vertices: Vec<u8>,
    indices: Vec<u8>,
    index_format: IndexFormat,
    vertex_count: u32,
    index_count: u32,
    draws: Vec<Draw>,
    bounds: Option<Bounds>,
}

#[derive(Clone, Copy)]
enum By {
    Vertex,
    Position,
    Uv,
}

#[derive(Clone, Copy)]
enum Data<'a> {
    F64x3(&'a [[f64; 3]]),
    F64x4(&'a [[f64; 4]]),
    F32x2(&'a [[f32; 2]]),
    F32x4(&'a [[f32; 4]]),
    U16x4(&'a [[u16; 4]]),
}

impl Data<'_> {
    fn format(self) -> Format {
        match self {
            Data::F64x3(_) => Format::Float32x3,
            Data::F64x4(_) | Data::F32x4(_) => Format::Float32x4,
            Data::F32x2(_) => Format::Float32x2,
            Data::U16x4(_) => Format::Uint16x4,
        }
    }

    fn write(self, at: usize, out: &mut Vec<u8>) -> Option<bool> {
        let mut floats = |values: &mut dyn Iterator<Item = f32>| {
            values.fold(true, |ok, v| {
                out.extend_from_slice(&v.to_le_bytes());
                ok && v.is_finite()
            })
        };
        Some(match self {
            Data::F64x3(d) => floats(&mut d.get(at)?.iter().map(|v| *v as f32)),
            Data::F64x4(d) => floats(&mut d.get(at)?.iter().map(|v| *v as f32)),
            Data::F32x2(d) => floats(&mut d.get(at)?.iter().copied()),
            Data::F32x4(d) => floats(&mut d.get(at)?.iter().copied()),
            Data::U16x4(d) => {
                d.get(at)?.iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
                true
            }
        })
    }
}

struct Column<'a> {
    semantic: Semantic,
    by: By,
    data: Data<'a>,
}

fn columns<'a>(mesh: &'a Mesh, u: &'a crate::Unified) -> Vec<Column<'a>> {
    let per_position = |len: usize| len != 0 && len == mesh.positions.len();
    let mut out = vec![Column { semantic: Semantic::Position, by: By::Vertex, data: Data::F64x3(&u.positions) }];
    if !u.normals.is_empty() {
        out.push(Column { semantic: Semantic::Normal, by: By::Vertex, data: Data::F64x3(&u.normals) });
    }
    if per_position(mesh.tangents.len()) && mesh.parts.iter().all(|p| p.has_tangents) {
        out.push(Column { semantic: Semantic::Tangent, by: By::Position, data: Data::F64x4(&mesh.tangents) });
    }
    if !u.uvs.is_empty() {
        out.push(Column { semantic: Semantic::TexCoord(0), by: By::Vertex, data: Data::F32x2(&u.uvs) });
        for (k, set) in (1u32..).zip(mesh.uv_sets.iter().skip(1)) {
            out.push(Column { semantic: Semantic::TexCoord(k), by: By::Uv, data: Data::F32x2(set) });
        }
    }
    if !u.colors.is_empty() {
        out.push(Column { semantic: Semantic::Color, by: By::Vertex, data: Data::F32x4(&u.colors) });
    }
    if per_position(mesh.joints.len()) {
        out.push(Column { semantic: Semantic::Joints, by: By::Position, data: Data::U16x4(&mesh.joints) });
    }
    if per_position(mesh.weights.len()) {
        out.push(Column { semantic: Semantic::Weights, by: By::Position, data: Data::F32x4(&mesh.weights) });
    }
    out
}

impl MeshBuffers {
    pub fn new(mesh: &Mesh, limits: &Limits) -> Result<MeshBuffers> {
        mesh.validate()?;
        let u = mesh.unified();
        let columns = columns(mesh, &u);
        let mut offset = 0u32;
        let attributes: Vec<Attribute> = columns
            .iter()
            .map(|c| {
                let a = Attribute { semantic: c.semantic, format: c.data.format(), offset };
                offset += a.format.size();
                a
            })
            .collect();
        let layout = Layout { stride: offset, attributes };
        let too_large = |what: &str| Error::TooLarge(format!("mesh buffers: {what}"));
        let vertex_count = u.positions.len();
        if vertex_count > limits.max_vertices {
            return Err(too_large(&format!("more than {} vertices", limits.max_vertices)));
        }
        let vertex_count_u32 = u32::try_from(vertex_count).map_err(|_| too_large("more vertices than 32-bit indices reach"))?;
        let index_count: usize = u.parts.iter().map(|p| p.len() * 3).sum();
        let index_count_u32 = u32::try_from(index_count).map_err(|_| too_large("more indices than 32 bits count"))?;
        let index_format = if vertex_count <= 65_536 { IndexFormat::Uint16 } else { IndexFormat::Uint32 };
        let index_bytes = index_count.checked_mul(index_format.size() as usize).map(|n| n.next_multiple_of(4));
        let vertex_bytes = vertex_count.checked_mul(layout.stride as usize);
        match vertex_bytes.zip(index_bytes).and_then(|(v, i)| v.checked_add(i)) {
            Some(total) if total <= limits.max_data_bytes => {}
            _ => return Err(too_large(&format!("more than {} bytes", limits.max_data_bytes))),
        }
        let mut vertices = Vec::with_capacity(vertex_bytes.unwrap_or(0));
        for (i, corner) in u.corners.iter().enumerate() {
            for c in &columns {
                let at = match c.by {
                    By::Vertex => i,
                    By::Position => corner.position as usize,
                    By::Uv => corner.uv as usize,
                };
                let bad = |what: &str| Error::Malformed(format!("mesh `{}`: {:?} of vertex {i} {what}", mesh.name, c.semantic));
                match c.data.write(at, &mut vertices) {
                    Some(true) => {}
                    Some(false) => return Err(bad("is not finite")),
                    None => return Err(bad("is missing")),
                }
            }
        }
        let mut indices = Vec::with_capacity(index_bytes.unwrap_or(0));
        let mut draws = Vec::with_capacity(u.parts.len());
        let mut first_index = 0u32;
        for (part, tris) in mesh.parts.iter().zip(&u.parts) {
            for i in tris.iter().flatten() {
                match index_format {
                    IndexFormat::Uint16 => indices.extend_from_slice(&(*i as u16).to_le_bytes()),
                    IndexFormat::Uint32 => indices.extend_from_slice(&i.to_le_bytes()),
                }
            }
            let count = (tris.len() * 3) as u32;
            draws.push(Draw { first_index, index_count: count, material: part.material });
            first_index += count;
        }
        indices.resize(indices.len().next_multiple_of(4), 0);
        Ok(MeshBuffers {
            layout,
            vertices,
            indices,
            index_format,
            vertex_count: vertex_count_u32,
            index_count: index_count_u32,
            draws,
            bounds: Bounds::of(&u.positions),
        })
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn vertex_bytes(&self) -> &[u8] {
        &self.vertices
    }

    pub fn index_bytes(&self) -> &[u8] {
        &self.indices
    }

    pub fn index_format(&self) -> IndexFormat {
        self.index_format
    }

    pub fn vertex_count(&self) -> u32 {
        self.vertex_count
    }

    pub fn index_count(&self) -> u32 {
        self.index_count
    }

    pub fn draws(&self) -> &[Draw] {
        &self.draws
    }

    pub fn bounds(&self) -> Option<Bounds> {
        self.bounds
    }

    pub fn draw_bytes(&self, draw: usize) -> Option<&[u8]> {
        let d = self.draws.get(draw)?;
        let size = self.index_format.size() as usize;
        let start = (d.first_index as usize).checked_mul(size)?;
        let end = start.checked_add((d.index_count as usize).checked_mul(size)?)?;
        self.indices.get(start..end)
    }
}

#[cfg(test)]
mod tests;
