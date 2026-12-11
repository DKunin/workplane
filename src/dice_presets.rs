// Reference face order and default layouts from PolyDiceGenerator and BOSL2.
// See THIRD_PARTY_NOTICES.txt. Coordinates use millimeters at the default sizes.

use super::Kind;

pub(super) type Geometry = (Vec<glam::DVec3>, Vec<Vec<usize>>);

// Face corners the engraved numbers point toward in the reference STLs, in Workplane face order.
pub(super) fn number_tips(kind: Kind) -> Option<&'static [usize]> {
    Some(match kind {
        Kind::D8 => &[4, 4, 4, 4, 1, 1, 1, 1],
        Kind::D12 => &[12, 9, 13, 11, 17, 4, 15, 2, 10, 8, 7, 6],
        Kind::D12Rhombic => &[12, 4, 11, 9, 11, 10, 10, 1, 4, 4, 3, 1],
        Kind::D20 => &[1, 7, 6, 5, 5, 8, 3, 3, 4, 4, 7, 8, 3, 6, 8, 4, 6, 7, 5, 10],
        _ => return None,
    })
}

pub(super) fn numbers(kind: Kind) -> &'static str {
    match kind {
        Kind::D8 => "1 3 7 5 4 2 8 6",
        Kind::D10 => "9 1 6 7 4 3 0 5 8 2",
        Kind::D00 => "90 10 60 70 40 30 00 50 80 20",
        Kind::D12 => "1 2 4 6 3 5 8 10 11 7 12 9",
        Kind::D12Rhombic => "1 6 2 8 10 4 3 7 9 5 12 11",
        Kind::D16 => "1 9 12 7 4 11 14 5 2 13 16 3 8 15 10 6",
        Kind::D20 => "1 19 13 11 9 7 3 17 5 15 16 10 8 18 12 2 4 6 14 20",
        Kind::D2 => "1 2",
        // The three first placements are followed by their flipped counterparts.
        Kind::D3 => "1 2 3 2 3 1",
        Kind::D4 => "3 4 3 3 2 2 4 4 1 1 1 2",
        Kind::D4Crystal => "1 3 4 2",
        Kind::D4Infinity => "1 3 4 2",
        Kind::D4Pyramid => "3 4 2 1",
        Kind::D6 => "1 6 2 5 4 3",
    }
}

pub(super) fn pentagonal_trapezohedron(long: f64, modifier: f64) -> Geometry {
    use glam::{DQuat, DVec3};
    // BOSL2's long-side/short-side construction, with the original Workplane face IDs.
    let half_step = std::f64::consts::PI / 5.;
    let cos = half_step.cos();
    let short = (5_f64.sqrt() - 2.).sqrt() * long - modifier / long;
    let half_separation = (half_step / 2.).sin().powi(2)
        * ((short.powi(2) + 2. * long.powi(2) * (cos - 1.))
            / ((cos - 1.) * (cos + (2. * half_step).cos())))
        .sqrt();
    let height = half_separation / (half_step / 2.).tan().powi(2);
    let radius = (long.powi(2) - (height - half_separation).powi(2)).sqrt();
    let axis_z = radius / radius.hypot(height + half_separation);
    let orientation = DQuat::from_rotation_y(axis_z.acos());
    let mut vertices = vec![DVec3::Z * height, DVec3::NEG_Z * height];
    for (steps, z) in [
        ([0, 2, 4, -4, -2], half_separation),
        ([1, 3, 5, -3, -1], -half_separation),
    ] {
        for step in steps {
            let (y, x) = (half_step * f64::from(step)).sin_cos();
            vertices.push(DVec3::new(radius * x, radius * y, z));
        }
    }
    for vertex in &mut vertices {
        *vertex = orientation * *vertex;
    }
    let faces = [
        [2, 7, 1, 11],
        [10, 6, 11, 1],
        [0, 2, 11, 6],
        [9, 5, 10, 1],
        [0, 6, 10, 5],
        [1, 8, 4, 9],
        [9, 4, 0, 5],
        [1, 7, 3, 8],
        [4, 8, 3, 0],
        [3, 7, 2, 0],
    ];
    (vertices, faces.into_iter().map(Vec::from).collect())
}

pub(super) fn polyhedron(kind: Kind) -> Geometry {
    let (vertices, faces): (&[[f64; 3]], &[&[usize]]) = match kind {
        Kind::D4 => (
            &[
                [-10., -10., -5.],
                [-3.66025404, 13.66025404, -5.],
                [13.66025404, -3.66025404, -5.],
                [0., 0., 15.],
            ],
            &[&[0, 2, 1], &[3, 2, 0], &[1, 3, 0], &[2, 3, 1]],
        ),
        Kind::D8 => (
            &[
                [-2.74519053, 10.24519053, 7.5],
                [10.24519053, -2.74519053, 7.5],
                [-7.5, -7.5, 7.5],
                [7.5, 7.5, -7.5],
                [-10.24519053, 2.74519053, -7.5],
                [2.74519053, -10.24519053, -7.5],
            ],
            &[
                &[5, 3, 4],
                &[3, 0, 4],
                &[2, 5, 4],
                &[0, 2, 4],
                &[5, 1, 3],
                &[1, 0, 3],
                &[1, 2, 0],
                &[5, 2, 1],
            ],
        ),
        Kind::D12 => (
            &[
                [-5.5623059, -4.04125179, 9.],
                [-5.5623059, 4.04125179, 9.],
                [-9., -6.53888275, 2.1246118],
                [2.1246118, -6.53888275, 9.],
                [-9., 6.53888275, 2.1246118],
                [2.1246118, 6.53888275, 9.],
                [-11.1246118, 0., -2.1246118],
                [6.8753882, 0., 9.],
                [-3.4376941, -10.58013454, -2.1246118],
                [3.4376941, -10.58013454, 2.1246118],
                [-3.4376941, 10.58013454, -2.1246118],
                [3.4376941, 10.58013454, 2.1246118],
                [-6.8753882, 0., -9.],
                [11.1246118, 0., 2.1246118],
                [-2.1246118, -6.53888275, -9.],
                [9., -6.53888275, -2.1246118],
                [-2.1246118, 6.53888275, -9.],
                [9., 6.53888275, -2.1246118],
                [5.5623059, -4.04125179, -9.],
                [5.5623059, 4.04125179, -9.],
            ],
            &[
                &[19, 16, 12, 14, 18],
                &[9, 15, 18, 14, 8],
                &[13, 17, 19, 18, 15],
                &[10, 16, 19, 17, 11],
                &[5, 11, 17, 13, 7],
                &[6, 12, 16, 10, 4],
                &[7, 13, 15, 9, 3],
                &[2, 8, 14, 12, 6],
                &[4, 10, 11, 5, 1],
                &[0, 3, 9, 8, 2],
                &[1, 5, 7, 3, 0],
                &[6, 4, 1, 0, 2],
            ],
        ),
        Kind::D12Rhombic => (
            &[
                [9., 0., 9.],
                [0., -6.36396103, 9.],
                [9., -6.36396103, 0.],
                [0., 6.36396103, 9.],
                [9., 6.36396103, 0.],
                [0., -12.72792206, 0.],
                [-9., 0., 9.],
                [9., 0., -9.],
                [0., 12.72792206, 0.],
                [-9., -6.36396103, 0.],
                [0., -6.36396103, -9.],
                [-9., 6.36396103, 0.],
                [0., 6.36396103, -9.],
                [-9., 0., -9.],
            ],
            &[
                &[7, 12, 13, 10],
                &[4, 8, 12, 7],
                &[8, 11, 13, 12],
                &[13, 11, 6, 9],
                &[3, 6, 11, 8],
                &[10, 13, 9, 5],
                &[2, 7, 10, 5],
                &[1, 5, 9, 6],
                &[3, 8, 4, 0],
                &[0, 4, 7, 2],
                &[6, 3, 0, 1],
                &[0, 2, 5, 1],
            ],
        ),
        Kind::D16 => (
            &[
                [8.00580063, 0., 7.99419516],
                [-8.00580063, 0., -7.99419516],
                [8.61520591, 0., -7.99419516],
                [6.18464695, 8.30447313, -5.56010767],
                [0.31675855, 11.74429853, 0.31629936],
                [-5.55112986, 8.30447313, 6.1927064],
                [-7.98168882, 0., 8.62679389],
                [-5.55112986, -8.30447313, 6.1927064],
                [0.31675855, -11.74429853, 0.31629936],
                [6.18464695, -8.30447313, -5.56010767],
                [7.35000713, 4.49434847, -7.99419516],
                [2.85891977, 10.85031704, -3.49658793],
                [-3.49243687, 10.85031704, 2.86398921],
                [-7.98352422, 4.49434847, 7.36159643],
                [-7.98352422, -4.49434847, 7.36159643],
                [-3.49243687, -10.85031704, 2.86398921],
                [2.85891977, -10.85031704, -3.49658793],
                [7.35000713, -4.49434847, -7.99419516],
            ],
            &[
                &[2, 10, 1, 17],
                &[9, 17, 1, 16],
                &[0, 2, 17, 9],
                &[15, 8, 16, 1],
                &[0, 9, 16, 8],
                &[14, 7, 15, 1],
                &[0, 8, 15, 7],
                &[1, 13, 6, 14],
                &[6, 0, 7, 14],
                &[1, 12, 5, 13],
                &[13, 5, 0, 6],
                &[1, 11, 4, 12],
                &[5, 12, 4, 0],
                &[11, 1, 10, 3],
                &[4, 11, 3, 0],
                &[3, 10, 2, 0],
            ],
        ),
        _ => unreachable!("polyhedron preset"),
    };
    (
        vertices
            .iter()
            .copied()
            .map(glam::DVec3::from_array)
            .collect(),
        faces.iter().map(|face| face.to_vec()).collect(),
    )
}

pub(super) fn curved(kind: Kind) -> Geometry {
    let mut bytes = match kind {
        Kind::D3 => include_bytes!("../assets/shapes/d3-preset.bin").as_slice(),
        Kind::D4Infinity => include_bytes!("../assets/shapes/d4i-preset.bin").as_slice(),
        _ => unreachable!("curved preset"),
    };
    // Each asset contains a point count, XYZ f32 triples, then one u16 index list per numbered plane.
    fn read<const N: usize>(bytes: &mut &[u8]) -> [u8; N] {
        let (value, rest) = bytes
            .split_first_chunk()
            .expect("complete bundled die preset");
        *bytes = rest;
        *value
    }
    let read_count = |bytes: &mut &[u8]| usize::from(u16::from_le_bytes(read(bytes)));
    let vertices = (0..read_count(&mut bytes))
        .map(|_| {
            glam::DVec3::from_array(std::array::from_fn(|_| {
                f64::from(f32::from_le_bytes(read(&mut bytes)))
            }))
        })
        .collect();
    let face_count = if kind == Kind::D3 { 3 } else { 4 };
    let faces = (0..face_count)
        .map(|_| {
            (0..read_count(&mut bytes))
                .map(|_| read_count(&mut bytes))
                .collect()
        })
        .collect();
    (vertices, faces)
}
