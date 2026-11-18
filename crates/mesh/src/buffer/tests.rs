use super::*;
use crate::{Corner, IDENTITY, Part};

fn le(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn attrs(layout: &Layout) -> Vec<(Semantic, Format, u32)> {
    layout.attributes.iter().map(|a| (a.semantic, a.format, a.offset)).collect()
}

#[cfg(feature = "obj")]
fn obj_quad() -> MeshBuffers {
    let text = "o Quad\nv 0 0 0\nv 2 0 0\nv 2 3 0\nv 0 3 -1\nusemtl a\nf 1 2 3\nusemtl b\nf 1 3 4\n";
    let scene = crate::obj::read(text.as_bytes(), &Limits::default(), &mut crate::no_external).unwrap();
    MeshBuffers::new(&scene.meshes[0], &Limits::default()).unwrap()
}

#[cfg(all(feature = "gltf", feature = "obj"))]
#[test]
fn layout_and_bounds_from_gltf_and_obj_fixtures() {
    let mut bin = le(&[0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, -1.0]);
    bin.extend(le(&[0.0, 0.0, 1.0].repeat(3)));
    bin.extend(le(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]));
    bin.extend([0u16, 1, 2].iter().flat_map(|v| v.to_le_bytes()));
    bin.extend([0, 0]);
    let json = serde_json::json!({
        "asset": { "version": "2.0" },
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
            { "buffer": 0, "byteOffset": 36, "byteLength": 36 },
            { "buffer": 0, "byteOffset": 72, "byteLength": 24 },
            { "buffer": 0, "byteOffset": 96, "byteLength": 6 }
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0.0, 0.0, -1.0], "max": [2.0, 3.0, 0.0] },
            { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3" },
            { "bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2" },
            { "bufferView": 3, "componentType": 5123, "count": 3, "type": "SCALAR" }
        ],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2 }, "indices": 3 }] }],
        "nodes": [{ "mesh": 0 }],
        "scenes": [{ "nodes": [0] }],
        "scene": 0
    });
    let glb = crate::gltf::glb_container(&serde_json::to_vec(&json).unwrap(), &bin).unwrap();
    let scene = crate::gltf::read(&glb, &Limits::default(), &mut crate::no_external).unwrap();
    let b = MeshBuffers::new(&scene.meshes[0], &Limits::default()).unwrap();
    assert_eq!(b.layout().stride, 32);
    assert_eq!(
        attrs(b.layout()),
        vec![(Semantic::Position, Format::Float32x3, 0), (Semantic::Normal, Format::Float32x3, 12), (Semantic::TexCoord(0), Format::Float32x2, 24)]
    );
    assert_eq!(b.index_format(), IndexFormat::Uint16);
    assert_eq!(b.index_bytes(), &[0, 0, 1, 0, 2, 0, 0, 0]);
    assert_eq!(b.index_count(), 3);
    assert_eq!(&b.vertex_bytes()[32..44], le(&[2.0, 0.0, 0.0]).as_slice());
    let triangle = Some(Bounds { min: [0.0, 0.0, -1.0], max: [2.0, 3.0, 0.0] });
    assert_eq!(b.bounds(), triangle);

    let q = obj_quad();
    assert_eq!(
        q.layout(),
        &Layout { stride: 12, attributes: vec![Attribute { semantic: Semantic::Position, format: Format::Float32x3, offset: 0 }] }
    );
    assert_eq!(q.vertex_count(), 4);
    assert_eq!(q.index_bytes(), &[0, 0, 1, 0, 2, 0, 0, 0, 2, 0, 3, 0]);
    assert_eq!(q.draws(), &[Draw { first_index: 0, index_count: 3, material: Some(0) }, Draw { first_index: 3, index_count: 3, material: Some(1) }]);
    assert_eq!(q.bounds(), triangle);
}

#[cfg(feature = "obj")]
#[test]
fn byte_view_is_zero_copy() {
    let b = obj_quad();
    assert!(std::ptr::eq(b.vertex_bytes(), b.vertex_bytes()));
    assert_eq!(b.draw_bytes(1).unwrap().as_ptr(), b.index_bytes()[6..].as_ptr());
    assert_eq!(b.draw_bytes(1).unwrap(), &[0, 0, 2, 0, 3, 0]);
    assert_eq!(b.draw_bytes(2), None);
    let p = b.vertex_bytes().as_ptr();
    let shared = std::sync::Arc::new(b);
    assert_eq!(shared.vertex_bytes().as_ptr(), p);
}

#[test]
fn every_attribute_in_order() {
    let mesh = Mesh {
        name: "full".into(),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 3],
        tangents: vec![[1.0, 0.0, 0.0, 1.0]; 3],
        uv_sets: vec![vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], vec![[0.5, 0.5]; 3]],
        colors: vec![[1.0, 0.0, 0.0, 1.0]; 3],
        joints: vec![[1, 2, 3, 4]; 3],
        weights: vec![[0.25; 4]; 3],
        parts: vec![Part { has_tangents: true, corners: (0..3).map(Corner::all).collect(), ..Part::default() }],
    };
    let b = MeshBuffers::new(&mesh, &Limits::default()).unwrap();
    assert_eq!(b.layout().stride, 96);
    assert_eq!(b.layout().attributes.iter().map(|a| a.offset).collect::<Vec<_>>(), vec![0, 12, 24, 40, 48, 56, 72, 80]);
    assert_eq!(
        b.layout().attributes.iter().map(|a| a.semantic).collect::<Vec<_>>(),
        vec![
            Semantic::Position,
            Semantic::Normal,
            Semantic::Tangent,
            Semantic::TexCoord(0),
            Semantic::TexCoord(1),
            Semantic::Color,
            Semantic::Joints,
            Semantic::Weights
        ]
    );
    assert_eq!(&b.vertex_bytes()[72..80], &[1, 0, 2, 0, 3, 0, 4, 0]);
    assert_eq!(&b.vertex_bytes()[48..56], le(&[0.5, 0.5]).as_slice());
    assert_eq!(b.layout().get(Semantic::Joints).map(|a| a.format), Some(Format::Uint16x4));
}

#[test]
fn wide_meshes_take_u32_indices_and_limits_fail_closed() {
    let n = 65_538u32;
    let wide = Mesh {
        name: "wide".into(),
        positions: (0..n).map(|i| [f64::from(i), 0.0, 0.0]).collect(),
        parts: vec![Part { corners: (0..n).map(Corner::at).collect(), ..Part::default() }],
        ..Mesh::default()
    };
    let b = MeshBuffers::new(&wide, &Limits::default()).unwrap();
    assert_eq!(b.index_format(), IndexFormat::Uint32);
    assert_eq!(b.index_bytes().len(), 65_538 * 4);
    assert_eq!(&b.index_bytes()[65_537 * 4..], &65_537u32.to_le_bytes());

    let tri = |p: [f64; 3]| Mesh {
        name: "tri".into(),
        positions: vec![p, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        parts: vec![Part { corners: (0..3).map(Corner::at).collect(), ..Part::default() }],
        ..Mesh::default()
    };
    let small = Limits { max_vertices: 2, ..Limits::default() };
    assert!(matches!(MeshBuffers::new(&tri([0.0; 3]), &small), Err(Error::TooLarge(_))));
    let tight = Limits { max_data_bytes: 36, ..Limits::default() };
    assert!(matches!(MeshBuffers::new(&tri([0.0; 3]), &tight), Err(Error::TooLarge(_))));
    assert_eq!(
        MeshBuffers::new(&tri([1e300, 0.0, 0.0]), &Limits::default()),
        Err(Error::Malformed("mesh `tri`: Position of vertex 0 is not finite".into()))
    );
    let mut broken = tri([0.0; 3]);
    broken.parts[0].corners[0].position = 9;
    assert!(matches!(MeshBuffers::new(&broken, &Limits::default()), Err(Error::Malformed(_))));

    let empty = MeshBuffers::new(&Mesh::default(), &Limits::default()).unwrap();
    assert_eq!(empty.bounds(), None);
    assert!(empty.vertex_bytes().is_empty());
    assert!(empty.index_bytes().is_empty());
}

#[test]
fn bounds_transform_and_union() {
    let unit = Bounds::of(&[[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]]).unwrap();
    let mut m = IDENTITY;
    m[12] = 5.0;
    assert_eq!(unit.transformed(&m), Bounds { min: [5.0, 0.0, 0.0], max: [6.0, 1.0, 1.0] });
    let mut half_turn = IDENTITY;
    half_turn[0] = -1.0;
    half_turn[5] = -1.0;
    assert_eq!(unit.transformed(&half_turn), Bounds { min: [-1.0, -1.0, 0.0], max: [0.0, 0.0, 1.0] });
    let left = Bounds { min: [-1.0, 2.0, 0.5], max: [0.0, 3.0, 0.5] };
    assert_eq!(unit.union(left), Bounds { min: [-1.0, 0.0, 0.0], max: [1.0, 3.0, 1.0] });
    assert_eq!(Bounds::of(&[]), None);
}
