use std::{
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use glam::Vec3;
use manifold_rust::{
    linalg::Vec3 as KernelVec,
    manifold::Manifold,
    types::{Error, MeshGL64},
};
use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    version: u32,
    pub objects: Vec<Object>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            version: VERSION,
            objects: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub name: String,
    pub position: [f64; 3],
    pub rotation: [f64; 3],
    pub hole: bool,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Box { size: [f64; 3] },
    Cylinder { size: [f64; 3], sides: i32 },
    Mesh(Arc<Mesh>),
    Group(Vec<Object>),
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub faces: Vec<[usize; 3]>,
}

impl Object {
    pub fn new(shape: Shape, position: [f64; 3]) -> Self {
        let name = match &shape {
            Shape::Box { .. } => "Box",
            Shape::Cylinder { .. } => "Cylinder",
            Shape::Mesh(_) => "Imported STL",
            Shape::Group(_) => "Group",
        };
        Self {
            name: name.into(),
            position,
            rotation: [0.; 3],
            hole: false,
            shape,
        }
    }

    pub fn dimensions_mut(&mut self) -> Option<&mut [f64; 3]> {
        match &mut self.shape {
            Shape::Box { size } | Shape::Cylinder { size, .. } => Some(size),
            _ => None,
        }
    }

    pub fn solid(&self) -> Result<Manifold> {
        ensure!(
            self.position
                .iter()
                .chain(&self.rotation)
                .all(|v| v.is_finite() && v.abs() <= 1e6),
            "Invalid object transform"
        );
        let body = match &self.shape {
            Shape::Box { size } => {
                validate_size(*size)?;
                Manifold::cube(vector(*size), true).translate(vector([0., 0., size[2] / 2.]))
            }
            Shape::Cylinder { size, sides } => {
                validate_size(*size)?;
                ensure!((8..=128).contains(sides), "Cylinder needs 8–128 sides");
                Manifold::cylinder(size[2], 0.5, 0.5, *sides).scale(vector([size[0], size[1], 1.]))
            }
            Shape::Mesh(mesh) => mesh.solid()?,
            Shape::Group(objects) => grouped_solid(objects)?,
        };
        let [x, y, z] = self.rotation;
        valid(body.rotate(x, y, z).translate(vector(self.position)))
            .with_context(|| format!("Evaluating {}", self.name))
    }
}

fn vector([x, y, z]: [f64; 3]) -> KernelVec {
    KernelVec::new(x, y, z)
}

fn validate_size(size: [f64; 3]) -> Result<()> {
    ensure!(
        size.into_iter().all(|v| (0.1..=10000.).contains(&v)),
        "Dimensions must be 0.1–10,000 mm"
    );
    Ok(())
}

fn valid(body: Manifold) -> Result<Manifold> {
    let status = body.status();
    ensure!(status == Error::NoError, "Geometry error: {status:?}");
    ensure!(!body.is_empty(), "Operation removes the entire solid");
    Ok(body)
}

fn grouped_solid(objects: &[Object]) -> Result<Manifold> {
    let mut solids = objects.iter().filter(|object| !object.hole);
    let mut body = solids
        .next()
        .context("Select at least one solid")?
        .solid()?;
    for object in solids {
        body = valid(body.union(&object.solid()?))?;
    }
    for object in objects.iter().filter(|object| object.hole) {
        body = valid(body.difference(&object.solid()?))?;
    }
    Ok(body)
}

pub fn group(mut objects: Vec<Object>) -> Result<Object> {
    let body = grouped_solid(&objects)?;
    let b = body.bounding_box();
    let position = [(b.min.x + b.max.x) / 2., (b.min.y + b.max.y) / 2., b.min.z];
    for object in &mut objects {
        for (coordinate, pivot) in object.position.iter_mut().zip(position) {
            *coordinate -= pivot;
        }
    }
    Ok(Object::new(Shape::Group(objects), position))
}

pub fn ungroup(object: &Object) -> Result<Vec<Object>> {
    let Shape::Group(children) = &object.shape else {
        anyhow::bail!("Select a group to ungroup");
    };
    let radians = object.rotation.map(f64::to_radians);
    let rotation = glam::DQuat::from_euler(glam::EulerRot::ZYX, radians[2], radians[1], radians[0]);
    let offset = glam::DVec3::from_array(object.position);
    let mut children = children.clone();
    for child in &mut children {
        let [x, y, z] = child.rotation.map(f64::to_radians);
        let combined = rotation * glam::DQuat::from_euler(glam::EulerRot::ZYX, z, y, x);
        let (z, y, x) = combined.to_euler(glam::EulerRot::ZYX);
        child.rotation = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
        child.position = (rotation * glam::DVec3::from_array(child.position) + offset).to_array();
    }
    Ok(children)
}

impl Mesh {
    fn solid(&self) -> Result<Manifold> {
        ensure!(!self.faces.is_empty(), "STL has no triangles");
        ensure!(
            self.vertices.iter().flatten().all(|v| v.is_finite()),
            "STL contains non-finite coordinates"
        );
        ensure!(
            self.faces
                .iter()
                .flatten()
                .all(|&index| index < self.vertices.len()),
            "Invalid mesh index"
        );
        let mesh = MeshGL64 {
            num_prop: 3,
            vert_properties: self
                .vertices
                .iter()
                .flatten()
                .map(|&v| f64::from(v))
                .collect(),
            tri_verts: self.faces.iter().flatten().map(|&i| i as u64).collect(),
            ..Default::default()
        };
        let body = valid(Manifold::from_mesh_gl64(&mesh))
            .context("STL must be a closed, consistently wound mesh")?;
        ensure!(
            body.volume() > 0.,
            "STL must enclose positive volume with outward-facing triangles"
        );
        Ok(body)
    }
}

pub fn triangles(body: &Manifold) -> impl Iterator<Item = [Vec3; 3]> + '_ {
    let mesh = body.get_mesh_gl64(-1);
    (0..mesh.num_tri()).map(move |index| {
        mesh.get_tri_verts(index)
            .map(|i| Vec3::from_array(mesh.get_vert_pos(i as usize).map(|v| v as f32)))
    })
}

pub fn import(path: &Path) -> Result<Object> {
    let mesh = stl_io::read_stl(&mut BufReader::new(File::open(path)?))?;
    let mesh = Mesh {
        vertices: mesh.vertices.iter().map(|v| [v[0], v[1], v[2]]).collect(),
        faces: mesh.faces.iter().map(|f| f.vertices).collect(),
    };
    mesh.solid()?;
    let mut object = Object::new(Shape::Mesh(Arc::new(mesh)), [0.; 3]);
    if let Some(name) = path.file_stem() {
        object.name = name.to_string_lossy().into_owned();
    }
    Ok(object)
}

pub fn export(scene: &Scene, path: &Path) -> Result<()> {
    let solids = scene.objects.iter().filter(|object| !object.hole);
    let mut merged = None::<Manifold>;
    for object in solids {
        let solid = object.solid()?;
        merged = Some(match merged {
            Some(body) => valid(body.union(&solid))?,
            None => solid,
        });
    }
    let body = merged.context("There are no solids to export")?;
    let facets: Vec<_> = triangles(&body)
        .map(|vertices| {
            let normal = (vertices[1] - vertices[0])
                .cross(vertices[2] - vertices[0])
                .normalize_or_zero();
            stl_io::Triangle {
                normal: stl_io::Normal::new(normal.to_array()),
                vertices: vertices.map(|v| stl_io::Vertex::new(v.to_array())),
            }
        })
        .collect();
    atomic_write(path, |writer| {
        stl_io::write_stl(writer, facets.iter())?;
        Ok(())
    })
}

pub fn open(path: &Path) -> Result<Scene> {
    let scene: Scene = serde_json::from_reader(BufReader::new(File::open(path)?))?;
    ensure!(
        scene.version == VERSION,
        "Unsupported Workplane file version"
    );
    for object in &scene.objects {
        object.solid()?;
    }
    Ok(scene)
}

pub fn save(scene: &Scene, path: &Path) -> Result<()> {
    atomic_write(path, |writer| {
        serde_json::to_writer(writer, scene)?;
        Ok(())
    })
}

fn atomic_write(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<&mut File>) -> Result<()>,
) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    let mut writer = BufWriter::new(temporary.as_file_mut());
    write(&mut writer)?;
    writer.flush()?;
    drop(writer);
    temporary.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn through_hole() -> (Object, Object) {
        let block = Object::new(
            Shape::Box {
                size: [40., 30., 10.],
            },
            [0.; 3],
        );
        let mut cutter = Object::new(
            Shape::Cylinder {
                size: [8., 8., 12.],
                sides: 48,
            },
            [2., 0., -1.],
        );
        cutter.hole = true;
        (block, cutter)
    }

    fn assert_volume(body: &Manifold, expected: f64) {
        assert!(
            (body.volume() - expected).abs() < 0.02,
            "actual {}, expected {expected}",
            body.volume()
        );
    }

    #[test]
    fn through_hole_survives_project_and_stl_round_trip() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("block.workplane");
        let stl = temp.path().join("block.stl");
        let (block, cutter) = through_hole();
        let cylinder_area = |radius: f64| 24. * radius.powi(2) * (TAU / 48.).sin();
        let expected = 12_000. - 10. * cylinder_area(4.);
        let mut scene = Scene::default();
        scene.objects.push(group(vec![block, cutter])?);
        assert_volume(&scene.objects[0].solid()?, expected);
        save(&scene, &project)?;
        let reopened = open(&project)?;
        assert_eq!(reopened, scene);
        let mut parts = ungroup(&reopened.objects[0])?;
        assert!(parts[1].hole);
        *parts[1].dimensions_mut().unwrap() = [12., 12., 12.];
        scene.objects[0] = group(parts)?;
        let expected = 12_000. - 10. * cylinder_area(6.);
        assert_volume(&scene.objects[0].solid()?, expected);
        save(&scene, &project)?;
        assert_eq!(open(&project)?, scene);
        export(&scene, &stl)?;
        stl_io::read_stl(&mut File::open(&stl)?)?.validate()?;
        let imported = import(&stl)?;
        assert_volume(&imported.solid()?, expected);
        scene.objects.push(imported);
        save(&scene, &project)?;
        assert_eq!(open(&project)?, scene);
        Ok(())
    }

    #[test]
    fn moved_rotated_group_ungroups_in_world_coordinates() -> Result<()> {
        let (block, cutter) = through_hole();
        let mut grouped = group(vec![block, cutter])?;
        grouped.position = [30., 15., 3.];
        grouped.rotation = [0., 0., 90.];
        let parts = ungroup(&grouped)?;
        assert!((parts[1].position[0] - 30.).abs() < 1e-8);
        assert!((parts[1].position[1] - 17.).abs() < 1e-8);
        let reconstructed = grouped_solid(&parts)?;
        assert_volume(&reconstructed, grouped.solid()?.volume());
        Ok(())
    }

    #[test]
    fn refuses_empty_groups_and_open_stl() -> Result<()> {
        let (block, cutter) = through_hole();
        assert!(group(vec![cutter.clone()]).is_err());
        let mut enclosing = cutter;
        enclosing.position = [0., 0., -1.];
        enclosing.shape = Shape::Box {
            size: [50., 50., 20.],
        };
        assert!(group(vec![block, enclosing]).is_err());
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("open.stl");
        std::fs::write(
            &path,
            "solid one\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid one\n",
        )?;
        assert!(import(&path).is_err());
        Ok(())
    }
}
