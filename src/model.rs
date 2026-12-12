use std::{
    fs::File,
    io::{BufReader, BufWriter, Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use glam::{DMat3, DQuat, DVec2, DVec3};
use manifold_rust::{
    linalg::{Mat3x4, Vec3 as KernelVec},
    manifold::Manifold,
    types::{Error, MeshGL64},
};
use serde::{Deserialize, Serialize};

const VERSION: u32 = 4;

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

impl Scene {
    pub fn fitted_die_blank(&self, index: usize, die: &crate::dice::Die) -> Result<Object> {
        let mut source = self
            .objects
            .get(index)
            .context("Die no longer exists")?
            .clone();
        source.shape = Shape::Die(die.clone());
        let mut right = source.solid()?.bounding_box().max.x;
        for (other, object) in self.objects.iter().enumerate() {
            if other != index || object.shape != source.shape {
                right = right.max(object.solid()?.bounding_box().max.x);
            }
        }

        let name = format!("{} Blank", die.kind.name());
        let mut blank = mesh_object(&name, die.fitted_blank()?)?;
        blank.rotation = source.rotation;
        blank.stretch = source.stretch;
        let bounds = blank.solid()?.bounding_box();
        blank.position = [right + 4. - bounds.min.x, source.position[1], -bounds.min.z];
        blank.solid()?;
        Ok(blank)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub name: String,
    pub position: [f64; 3],
    pub rotation: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stretch: Option<[[f64; 3]; 3]>,
    pub hole: bool,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Box { size: [f64; 3] },
    Cylinder { size: [f64; 3], sides: i32 },
    Text(crate::lettering::Text),
    Die(crate::dice::Die),
    Mesh(Arc<Mesh>),
    Group(Vec<Object>),
}

#[derive(Clone, Copy)]
pub struct Footprint {
    pub min: DVec3,
    pub span: DVec2,
    pub height: f64,
    pub basis: DMat3,
}

impl Footprint {
    pub fn dimensions(self) -> DVec3 {
        self.span.extend(self.height)
    }

    pub fn point(self, fraction: DVec2) -> DVec3 {
        self.min + self.basis * (self.span * fraction).extend(0.)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub faces: Vec<[usize; 3]>,
}

impl PartialEq for Mesh {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || (self.vertices == other.vertices && self.faces == other.faces)
    }
}

impl Object {
    pub fn new(shape: Shape, position: [f64; 3]) -> Self {
        let name = match &shape {
            Shape::Box { .. } => "Box",
            Shape::Cylinder { .. } => "Cylinder",
            Shape::Text(_) => "Text",
            Shape::Die(die) => die.kind.name(),
            Shape::Mesh(_) => "Imported STL",
            Shape::Group(_) => "Group",
        };
        Self {
            name: name.into(),
            position,
            rotation: [0.; 3],
            stretch: None,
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

    fn has_untransformed_dimensions(&self) -> bool {
        self.stretch.is_none()
            && self.rotation == [0.; 3]
            && matches!(self.shape, Shape::Box { .. } | Shape::Cylinder { .. })
    }

    fn orientation(&self) -> DQuat {
        let [x, y, z] = self.rotation.map(f64::to_radians);
        DQuat::from_euler(glam::EulerRot::ZYX, z, y, x)
    }

    pub fn set_orientation(&mut self, orientation: DQuat) {
        let (z, y, x) = orientation.to_euler(glam::EulerRot::ZYX);
        self.rotation = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
    }

    pub fn workplane_angle(&self, basis: DMat3) -> f64 {
        let orientation = self.orientation();
        let local = basis.transpose() * (orientation * DVec3::X);
        let heading = if local.truncate().length_squared() > 1e-12 {
            local.truncate()
        } else {
            let local = basis.transpose() * (orientation * DVec3::Y);
            DVec2::new(local.y, -local.x)
        };
        heading.y.atan2(heading.x).to_degrees()
    }

    pub fn turn(&mut self, axis: DVec3, degrees: f64) {
        if degrees != 0. {
            self.set_orientation(
                DQuat::from_axis_angle(axis, degrees.to_radians()) * self.orientation(),
            );
        }
    }

    pub fn align_to_plane(&mut self, basis: DMat3) {
        let angle = self.workplane_angle(basis).to_radians();
        self.set_orientation(DQuat::from_mat3(&basis) * DQuat::from_rotation_z(angle));
    }

    fn stretch_matrix(&self) -> DMat3 {
        self.stretch
            .as_ref()
            .map(DMat3::from_cols_array_2d)
            .unwrap_or(DMat3::IDENTITY)
    }

    pub fn linear_transform(&self) -> DMat3 {
        DMat3::from_quat(self.orientation()) * self.stretch_matrix()
    }

    fn set_stretch(&mut self, stretch: DMat3) {
        self.stretch = (stretch != DMat3::IDENTITY).then(|| stretch.to_cols_array_2d());
    }

    pub fn resize_height(&mut self, bottom: f64, height: f64, target: f64) -> Result<()> {
        ensure!(
            height > 0. && target.is_finite() && target > 0.,
            "Invalid height"
        );
        if target == height {
            return Ok(());
        }
        if self.has_untransformed_dimensions() && (0.1..=10000.).contains(&target) {
            self.dimensions_mut().expect("primitive dimensions")[2] = target;
            return Ok(());
        }
        self.stretch_world(
            DVec3::new(0., 0., bottom),
            DMat3::from_diagonal(DVec3::new(1., 1., target / height)),
        )
    }

    pub fn resize_exact(&mut self, bounds: Footprint, axis: usize, target: f64) -> Result<()> {
        ensure!(
            (0.1..=10_000.).contains(&target),
            "Enter a size from 0.1 to 10,000 mm"
        );
        let original = bounds.dimensions()[axis];
        ensure!(
            original.is_finite() && original > 0.,
            "Invalid object dimension"
        );
        if (target - original).abs() <= 1e-10 {
            return Ok(());
        }
        let mut scales = DVec3::ONE;
        scales[axis] = target / original;
        let stretch = bounds.basis * DMat3::from_diagonal(scales) * bounds.basis.transpose();
        if self.has_aligned_dimensions(bounds.basis) {
            let position = Self::scaled_position(self.position, bounds.min, stretch)?;
            let dimensions = self.dimensions_mut().expect("primitive dimensions");
            let authored = target * (dimensions[axis] / original);
            if (0.1..=10_000.).contains(&authored) {
                dimensions[axis] = authored;
                self.position = position;
                return Ok(());
            }
        }
        self.stretch_world(bounds.min, stretch)
    }

    fn has_aligned_dimensions(&self, basis: DMat3) -> bool {
        self.stretch.is_none()
            && matches!(self.shape, Shape::Box { .. } | Shape::Cylinder { .. })
            && DMat3::from_quat(self.orientation()).abs_diff_eq(basis, 1e-10)
    }

    pub fn resize_footprint(
        &mut self,
        footprint: Footprint,
        directions: DVec2,
        movement: DVec2,
        snap: f64,
        centered: bool,
    ) -> Result<()> {
        let span = footprint.span;
        ensure!(
            span.is_finite() && span.min_element() > 0.,
            "Invalid footprint"
        );
        let local = self.has_aligned_dimensions(footprint.basis);
        let original = if local {
            DVec3::from_array(*self.dimensions_mut().expect("primitive dimensions")).truncate()
        } else {
            span
        };
        let min_size = original.min(DVec2::splat(0.1));
        let max_size = original.max(DVec2::splat(10_000.));
        let (anchor, targets) = if centered {
            let diagonal = directions * span * 0.5;
            let fraction = movement.dot(diagonal) / diagonal.length_squared();
            let largest = span.max_element();
            let snapped = ((fraction * largest / snap).round() * snap) / largest;
            let factor = (1. + snapped).clamp(
                (min_size / original).max_element(),
                (max_size / original).min_element(),
            );
            let anchor = footprint.point(DVec2::splat(0.5));
            if matches!(self.shape, Shape::Mesh(_)) {
                let height = footprint.height;
                ensure!(height.is_finite() && height > 0., "Invalid height");
                let factor = factor.clamp(height.min(0.1) / height, height.max(10_000.) / height);
                return self.stretch_world(anchor, DMat3::from_diagonal(DVec3::splat(factor)));
            }
            (anchor, (original * factor).clamp(min_size, max_size))
        } else {
            let anchor = footprint.point((DVec2::ONE - directions) * 0.5);
            let movement = (movement / snap).round() * snap;
            let targets = original + directions * movement * (original / span);
            (anchor, targets.clamp(min_size, max_size))
        };
        if targets == original {
            return Ok(());
        }
        let scale = DMat3::from_diagonal((targets / original).extend(1.));
        let stretch = footprint.basis * scale * footprint.basis.transpose();
        if local {
            let position = Self::scaled_position(self.position, anchor, stretch)?;
            let size = self.dimensions_mut().expect("primitive dimensions");
            size[..2].copy_from_slice(&targets.to_array());
            self.position = position;
            Ok(())
        } else {
            self.stretch_world(anchor, stretch)
        }
    }

    fn scaled_position(position: [f64; 3], anchor: DVec3, stretch: DMat3) -> Result<[f64; 3]> {
        let position = DVec3::from_array(position);
        let next = position + (stretch - DMat3::IDENTITY) * (position - anchor);
        ensure!(
            next.is_finite() && next.abs().max_element() <= 1e6,
            "Resized shape is outside the work area"
        );
        Ok(next.to_array())
    }

    fn stretch_world(&mut self, anchor: DVec3, stretch: DMat3) -> Result<()> {
        if stretch == DMat3::IDENTITY {
            return Ok(());
        }
        let position = Self::scaled_position(self.position, anchor, stretch)?;
        // Express the world stretch in the object's local coordinate system.
        let rotation = DMat3::from_quat(self.orientation());
        self.set_stretch(rotation.transpose() * stretch * rotation * self.stretch_matrix());
        self.position = position;
        Ok(())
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
            Shape::Text(text) => text.solid()?,
            Shape::Die(die) => die.solid()?,
            Shape::Group(objects) => grouped_solid(objects)?,
        };
        let body = if let Some(stretch) = self.stretch {
            let matrix = DMat3::from_cols_array_2d(&stretch);
            ensure!(
                matrix.is_finite() && matrix.determinant().is_finite() && matrix.determinant() > 0.,
                "Invalid object stretch"
            );
            let [a, b, c] = stretch.map(vector);
            body.transform(&Mat3x4::from_cols(a, b, c, KernelVec::new(0., 0., 0.)))
        } else {
            body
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

#[derive(Clone, Copy)]
pub enum AlignAxis {
    X,
    Y,
}

#[derive(Clone, Copy)]
pub enum AlignPoint {
    Min,
    Center,
    Max,
}

pub fn align(
    scene: &mut Scene,
    reference: usize,
    moving: impl IntoIterator<Item = usize>,
    axis: AlignAxis,
    point: AlignPoint,
) -> Result<()> {
    let coordinate = match axis {
        AlignAxis::X => 0,
        AlignAxis::Y => 1,
    };
    let anchor = |object: &Object| {
        let bounds = object.solid()?.bounding_box();
        let (min, max) = match axis {
            AlignAxis::X => (bounds.min.x, bounds.max.x),
            AlignAxis::Y => (bounds.min.y, bounds.max.y),
        };
        Ok::<_, anyhow::Error>(match point {
            AlignPoint::Min => min,
            AlignPoint::Center => f64::midpoint(min, max),
            AlignPoint::Max => max,
        })
    };
    let target = anchor(
        scene
            .objects
            .get(reference)
            .context("Missing reference object")?,
    )?;
    let positions = moving
        .into_iter()
        .filter(|&index| index != reference)
        .map(|index| {
            let object = scene
                .objects
                .get(index)
                .context("Missing object to align")?;
            let position = object.position[coordinate] + (target - anchor(object)?);
            ensure!(
                position.is_finite() && position.abs() <= 1e6,
                "Aligned position is outside the work area"
            );
            Ok((index, position))
        })
        .collect::<Result<Vec<_>>>()?;
    for (index, position) in positions {
        scene.objects[index].position[coordinate] = position;
    }
    Ok(())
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
    let rotation = object.orientation();
    let offset = DVec3::from_array(object.position);
    let parent_linear = DMat3::from_quat(rotation) * object.stretch_matrix();
    let mut children = children.clone();
    for child in &mut children {
        let orientation = child.orientation();
        let combined = rotation * orientation;
        let (z, y, x) = combined.to_euler(glam::EulerRot::ZYX);
        child.rotation = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
        let position = DVec3::from_array(child.position);
        if object.stretch.is_some() {
            let linear = parent_linear * DMat3::from_quat(orientation) * child.stretch_matrix();
            child.set_stretch(DMat3::from_quat(child.orientation()).transpose() * linear);
            child.position = (parent_linear * position + offset).to_array();
        } else {
            child.position = (rotation * position + offset).to_array();
        }
    }
    Ok(children)
}

impl Mesh {
    pub(crate) fn solid(&self) -> Result<Manifold> {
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

pub fn triangles(body: &Manifold) -> impl Iterator<Item = [DVec3; 3]> + '_ {
    let mesh = body.get_mesh_gl64(-1);
    (0..mesh.num_tri()).map(move |index| {
        mesh.get_tri_verts(index)
            .map(|i| DVec3::from_array(mesh.get_vert_pos(i as usize)))
    })
}

pub fn mesh_object(name: &str, body: Manifold) -> Result<Object> {
    let mesh = valid(body)?.get_mesh_gl64(-1);
    let mesh = Mesh {
        vertices: (0..mesh.num_vert())
            .map(|index| {
                DVec3::from_array(mesh.get_vert_pos(index))
                    .as_vec3()
                    .to_array()
            })
            .collect(),
        faces: (0..mesh.num_tri())
            .map(|index| mesh.get_tri_verts(index).map(|vertex| vertex as usize))
            .collect(),
    };
    mesh.solid()?;
    let mut object = Object::new(Shape::Mesh(Arc::new(mesh)), [0.; 3]);
    object.name = name.into();
    Ok(object)
}

fn read_stl(reader: &mut (impl Read + Seek)) -> Result<Mesh> {
    let mesh = stl_io::read_stl(reader)?;
    Ok(Mesh {
        vertices: mesh.vertices.iter().map(|v| [v[0], v[1], v[2]]).collect(),
        faces: mesh.faces.iter().map(|f| f.vertices).collect(),
    })
}

pub fn palette_mesh(name: &str, data: &[u8], position: [f64; 3]) -> Result<Object> {
    let mut mesh = read_stl(&mut Cursor::new(data))?;
    let (min, max) = mesh.vertices.iter().fold(
        (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
        |(min, max), &vertex| {
            let point = DVec3::from_array(vertex.map(f64::from));
            (min.min(point), max.max(point))
        },
    );
    let origin = min.midpoint(max).with_z(min.z);
    for vertex in &mut mesh.vertices {
        *vertex = (DVec3::from_array(vertex.map(f64::from)) - origin)
            .as_vec3()
            .to_array();
    }
    mesh.solid()?;
    let mut object = Object::new(Shape::Mesh(Arc::new(mesh)), position);
    object.name = name.into();
    Ok(object)
}

pub fn import(path: &Path) -> Result<Object> {
    let mesh = read_stl(&mut BufReader::new(File::open(path)?))?;
    mesh.solid()?;
    let mut object = Object::new(Shape::Mesh(Arc::new(mesh)), [0.; 3]);
    if let Some(name) = path.file_stem() {
        object.name = name.to_string_lossy().into_owned();
    }
    Ok(object)
}

#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub fn export(scene: &Scene, path: &Path) -> Result<()> {
    let body = export_body(scene.objects.iter().filter(|object| !object.hole))?;
    atomic_write(path, |writer| write_stl(writer, &body))
}

pub enum StlExport<'a> {
    Combined,
    Separate,
    Selection(&'a [usize]),
}

pub fn export_stl(
    scene: &Scene,
    directory: &Path,
    project: &str,
    mode: StlExport<'_>,
) -> Result<Vec<PathBuf>> {
    let project = stl_name(project, "Untitled");
    let solids = || scene.objects.iter().filter(|object| !object.hole);
    let jobs: Vec<_> = match mode {
        StlExport::Combined => vec![(project, solids().collect())],
        StlExport::Separate => solids()
            .map(|object| {
                let name = stl_name(&object.name, "Model");
                (format!("{project}-{name}"), vec![object])
            })
            .collect(),
        StlExport::Selection(indices) => {
            let objects = indices
                .iter()
                .map(|&index| {
                    scene
                        .objects
                        .get(index)
                        .context("Selected model no longer exists")
                })
                .collect::<Result<Vec<_>>>()?;
            if let [object] = objects.as_slice() {
                let name = stl_name(&object.name, "Model");
                vec![(format!("{project}-{name}"), objects)]
            } else {
                let objects = objects.into_iter().filter(|object| !object.hole).collect();
                vec![(format!("{project}-Selection"), objects)]
            }
        }
    };
    ensure!(!jobs.is_empty(), "There are no solids to export");

    // Prepare all meshes before creating any of the requested destination files.
    let staged = jobs
        .into_iter()
        .map(|(name, objects)| {
            let body = export_body(objects).with_context(|| format!("Building {name}.stl"))?;
            let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
            let mut writer = BufWriter::new(temporary.as_file_mut());
            write_stl(&mut writer, &body)?;
            writer.flush()?;
            drop(writer);
            Ok((name, temporary.into_temp_path()))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut exported = Vec::with_capacity(staged.len());
    for (name, mut temporary) in staged {
        for number in 1.. {
            let filename = if number == 1 {
                format!("{name}.stl")
            } else {
                format!("{name}-{number}.stl")
            };
            let path = directory.join(filename);
            match temporary.persist_noclobber(&path) {
                Ok(_) => {
                    exported.push(path);
                    break;
                }
                Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                    temporary = error.path;
                }
                Err(error) => {
                    return Err(error.error).with_context(|| {
                        format!(
                            "Could not write {}. {} STL files exported",
                            path.display(),
                            exported.len()
                        )
                    });
                }
            }
        }
    }
    Ok(exported)
}

fn stl_name(name: &str, fallback: &str) -> String {
    let mut safe = String::new();
    for character in name.trim_matches([' ', '.']).chars() {
        let character = if character.is_control() || "<>:\"/\\|?*".contains(character) {
            '-'
        } else {
            character
        };
        if safe.len() + character.len_utf8() > 120 {
            break;
        }
        safe.push(character);
    }
    let safe = safe.trim_end_matches([' ', '.']);
    if safe.is_empty() {
        return fallback.into();
    }
    // Windows reserves device names even for files that have an extension.
    let stem = safe
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || port.is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    {
        return format!("_{safe}");
    }
    safe.into()
}

fn export_body<'a>(solids: impl IntoIterator<Item = &'a Object>) -> Result<Manifold> {
    let mut merged = None::<Manifold>;
    for object in solids {
        let solid = object.solid()?;
        merged = Some(match merged {
            Some(body) => valid(body.union(&solid))?,
            None => solid,
        });
    }
    merged.context("There are no solids to export")
}

fn write_stl(writer: &mut impl Write, body: &Manifold) -> Result<()> {
    let facets: Vec<_> = triangles(body)
        .map(|vertices| {
            let vertices = vertices.map(|vertex| vertex.as_vec3());
            let normal = (vertices[1] - vertices[0])
                .cross(vertices[2] - vertices[0])
                .normalize_or_zero();
            stl_io::Triangle {
                normal: stl_io::Normal::new(normal.to_array()),
                vertices: vertices.map(|v| stl_io::Vertex::new(v.to_array())),
            }
        })
        .collect();
    stl_io::write_stl(writer, facets.iter())?;
    Ok(())
}

#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub fn open(path: &Path) -> Result<Scene> {
    decode_project(BufReader::new(File::open(path)?))
}

fn decode_project(reader: impl Read) -> Result<Scene> {
    let mut scene: Scene = serde_json::from_reader(reader)?;
    ensure!(
        (1..=VERSION).contains(&scene.version),
        "Unsupported Workplane file version"
    );
    for object in &scene.objects {
        object.solid()?;
    }
    scene.version = VERSION;
    Ok(scene)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProjectRevision(u64);

impl ProjectRevision {
    fn read(file: &mut File) -> Result<Self> {
        use std::{collections::hash_map::DefaultHasher, hash::Hasher};
        let mut hash = DefaultHasher::new();
        let mut buffer = [0; 16 * 1024];
        file.rewind()?;
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.write(&buffer[..count]);
        }
        Ok(Self(hash.finish()))
    }
}

pub(crate) fn open_versioned(path: &Path) -> Result<(Scene, ProjectRevision)> {
    let mut file = File::open(path)?;
    let revision = ProjectRevision::read(&mut file)?;
    file.rewind()?;
    let scene = decode_project(BufReader::new(&mut file))?;
    ensure!(
        ProjectRevision::read(&mut file)? == revision,
        "This project changed while opening. Try opening it again."
    );
    Ok((scene, revision))
}

#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub fn save(scene: &Scene, path: &Path) -> Result<()> {
    atomic_write(path, |writer| {
        serde_json::to_writer(writer, scene)?;
        Ok(())
    })
}

pub(crate) fn save_versioned(
    scene: &Scene,
    path: &Path,
    expected: Option<ProjectRevision>,
) -> Result<ProjectRevision> {
    atomic_write_checked(
        path,
        |writer| {
            serde_json::to_writer(writer, scene)?;
            Ok(())
        },
        |temporary| {
            let revision = ProjectRevision::read(temporary)?;
            if let Some(expected) = expected {
                let actual = File::open(path).and_then(|mut file| {
                    ProjectRevision::read(&mut file).map_err(std::io::Error::other)
                });
                ensure!(
                    actual.is_ok_and(|actual| actual == expected),
                    "This project changed in Files or on another device. Reopen it or use Save As to keep your edits in a separate file."
                );
            }
            Ok(revision)
        },
    )
}

pub(crate) fn atomic_write(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<&mut File>) -> Result<()>,
) -> Result<()> {
    atomic_write_checked(path, write, |_| Ok(()))
}

fn atomic_write_checked<T>(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<&mut File>) -> Result<()>,
    check: impl FnOnce(&mut File) -> Result<T>,
) -> Result<T> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    let mut writer = BufWriter::new(temporary.as_file_mut());
    write(&mut writer)?;
    writer.flush()?;
    drop(writer);
    let result = check(temporary.as_file_mut())?;
    temporary.persist(path)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    #[test]
    fn stl_exports_union_or_each_model_under_project_names_without_replacing_files() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let box_at = |x| Object::new(Shape::Box { size: [10.; 3] }, [x, 0., 0.]);
        let mut first = box_at(0.);
        first.name = "D6/D8".into();
        let mut second = box_at(5.);
        second.name = first.name.clone();
        let mut hole = box_at(40.);
        hole.hole = true;
        let scene = Scene {
            objects: vec![first, second, hole],
            ..Scene::default()
        };
        let folder = directory.path();
        let combined = export_stl(&scene, folder, "Dice set.v2", StlExport::Combined)?;
        assert_eq!(combined, [folder.join("Dice set.v2.stl")]);
        assert!((import(&combined[0])?.solid()?.volume() - 1500.).abs() < 1e-6);

        let existing = folder.join("Dice set.v2-D6-D8.stl");
        std::fs::write(&existing, b"keep")?;
        let files = export_stl(&scene, folder, "Dice set.v2", StlExport::Separate)?;
        assert_eq!(
            files,
            [
                folder.join("Dice set.v2-D6-D8-2.stl"),
                folder.join("Dice set.v2-D6-D8-3.stl")
            ]
        );
        assert_eq!(std::fs::read(existing)?, b"keep");
        for (index, path) in files.iter().enumerate() {
            let body = import(path)?.solid()?;
            assert!((body.volume() - 1000.).abs() < 1e-6);
            assert!((body.bounding_box().min.x - (index as f64 * 5. - 5.)).abs() < 1e-6);
        }
        Ok(())
    }

    #[test]
    fn separate_stl_export_writes_no_files_when_a_model_cannot_build() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let scene = Scene {
            objects: vec![
                Object::new(Shape::Box { size: [10.; 3] }, [0.; 3]),
                Object::new(Shape::Box { size: [0.; 3] }, [0.; 3]),
            ],
            ..Scene::default()
        };
        assert!(export_stl(&scene, directory.path(), "Sample", StlExport::Separate).is_err());
        assert_eq!(std::fs::read_dir(directory.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn versioned_save_does_not_replace_a_project_edited_on_another_device() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("Shared.workplane");
        let blank = Scene::default();
        let before = save_versioned(&blank, &path, None)?;
        assert!(open_versioned(&path)?.1 == before);
        let mut external = blank.clone();
        external.objects.push(through_hole().0);
        save(&external, &path)?;
        assert!(save_versioned(&blank, &path, Some(before)).is_err());
        let (current, actual) = open_versioned(&path)?;
        assert_eq!(current, external);
        let after = save_versioned(&blank, &path, Some(actual))?;
        let (current, actual) = open_versioned(&path)?;
        assert_eq!(current, blank);
        assert!(after == actual);
        Ok(())
    }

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
    fn corner_resize_keeps_the_opposite_bounds_for_cylinders_and_rotated_groups() -> Result<()> {
        let cylinder = Object::new(
            Shape::Cylinder {
                size: [18., 23., 11.],
                sides: 15,
            },
            [6., 4., 7.],
        );
        let (block, cutter) = through_hole();
        let mut grouped = group(vec![block, cutter])?;
        grouped.rotation = [20., 15., 30.];

        for mut object in [cylinder, grouped] {
            let before = object.solid()?.bounding_box();
            let min = DVec3::new(before.min.x, before.min.y, before.min.z);
            let max = DVec3::new(before.max.x, before.max.y, before.max.z);
            object.resize_footprint(
                Footprint {
                    min,
                    span: (max - min).truncate(),
                    height: max.z - min.z,
                    basis: DMat3::IDENTITY,
                },
                DVec2::new(-1., 1.),
                DVec2::new(-3., 5.),
                1.,
                false,
            )?;
            let after = object.solid()?.bounding_box();
            let actual_min = DVec3::new(after.min.x, after.min.y, after.min.z);
            let actual_max = DVec3::new(after.max.x, after.max.y, after.max.z);
            assert!(actual_min.distance(min - DVec3::new(3., 0., 0.)) < 1e-8);
            assert!(actual_max.distance(max + DVec3::new(0., 5., 0.)) < 1e-8);
        }
        Ok(())
    }

    #[test]
    fn height_resize_preserves_rotated_group_footprint_and_editability() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("resized.workplane");
        let (block, cutter) = through_hole();
        let mut object = group(vec![block, cutter])?;
        object.rotation = [20., 15., 30.];
        object.position = [4., 7., 13.];
        let before = object.solid()?;
        let bounds = before.bounding_box();
        let height = bounds.max.z - bounds.min.z;
        let target = height * 1.65;
        object.resize_height(bounds.min.z, height, target)?;
        let scene = Scene {
            objects: vec![object],
            ..Scene::default()
        };
        save(&scene, &path)?;
        let scene = open(&path)?;
        let object = &scene.objects[0];
        let resized = object.solid()?;
        let actual = resized.bounding_box();
        for (a, b) in [
            (actual.min.x, bounds.min.x),
            (actual.max.x, bounds.max.x),
            (actual.min.y, bounds.min.y),
            (actual.max.y, bounds.max.y),
            (actual.min.z, bounds.min.z),
            (actual.max.z, bounds.min.z + target),
        ] {
            assert!((a - b).abs() < 1e-8, "{a} vs {b}");
        }
        let children = ungroup(object)?;
        assert!(children[1].hole);
        assert!(children[1].stretch.is_some());
        assert_volume(&resized, before.volume() * 1.65);
        let reconstructed = grouped_solid(&children)?;
        assert_volume(&reconstructed, resized.volume());
        let stl = temp.path().join("resized.stl");
        export(&scene, &stl)?;
        stl_io::read_stl(&mut File::open(&stl)?)?.validate()?;
        let mut imported = import(&stl)?;
        let imported_bounds = imported.solid()?.bounding_box();
        imported.resize_height(
            imported_bounds.min.z,
            imported_bounds.max.z - imported_bounds.min.z,
            target * 0.6,
        )?;
        let imported_bounds = imported.solid()?.bounding_box();
        assert!((imported_bounds.max.z - imported_bounds.min.z - target * 0.6).abs() < 1e-8);
        Ok(())
    }

    #[test]
    fn opens_legacy_scene_without_stretch() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("legacy.workplane");
        std::fs::write(
            &path,
            r#"{"version":1,"objects":[{"name":"Box","position":[3,4,5],"rotation":[0,0,0],"hole":false,"shape":{"Box":{"size":[23,24,25]}}}]}"#,
        )?;
        let scene = open(&path)?;
        assert_eq!(scene.version, VERSION);
        assert_eq!(scene.objects[0].stretch, None);
        assert_volume(&scene.objects[0].solid()?, 23. * 24. * 25.);
        Ok(())
    }

    #[test]
    fn aligns_off_center_cutter_and_exports_watertight_stl() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("centered-cut.stl");
        let (mut block, mut cutter) = through_hole();
        block.position = [3., -4., 0.];
        cutter.position = [15.25, 8.5, -1.];
        let mut scene = Scene {
            objects: vec![cutter.clone(), block.clone()],
            ..Default::default()
        };

        align(&mut scene, 1, [0, 1], AlignAxis::X, AlignPoint::Center)?;
        assert_eq!(scene.objects[0].position, [3., 8.5, -1.]);
        align(&mut scene, 1, [0, 1], AlignAxis::Y, AlignPoint::Center)?;
        assert_eq!(scene.objects[1], block);
        cutter.position = [3., -4., -1.];
        assert_eq!(scene.objects[0], cutter);

        scene.objects = vec![group(scene.objects)?];
        export(&scene, &path)?;
        stl_io::read_stl(&mut File::open(&path)?)?.validate()?;
        let cut_volume = 10. * 24. * 4_f64.powi(2) * (TAU / 48.).sin();
        assert_volume(&import(&path)?.solid()?, 12_000. - cut_volume);
        Ok(())
    }

    #[test]
    fn aligns_world_edges_and_leaves_scene_intact_on_error() -> Result<()> {
        let (block, mut cutter) = through_hole();
        cutter.shape = Shape::Box {
            size: [8., 4., 12.],
        };
        cutter.rotation[2] = 90.;
        let mut scene = Scene {
            objects: vec![block.clone(), cutter],
            ..Default::default()
        };
        let before = scene.clone();
        assert!(align(&mut scene, 0, [1, 2], AlignAxis::X, AlignPoint::Min).is_err());
        assert_eq!(scene, before);
        align(&mut scene, 0, [1], AlignAxis::X, AlignPoint::Min)?;
        align(&mut scene, 0, [1], AlignAxis::Y, AlignPoint::Max)?;
        let bounds = scene.objects[1].solid()?.bounding_box();
        assert!((bounds.min.x + 20.).abs() < 1e-8);
        assert!((bounds.max.y - 15.).abs() < 1e-8);
        assert_eq!(scene.objects[1].position[2], -1.);
        assert_eq!(scene.objects[0], block);
        Ok(())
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
