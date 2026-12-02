use std::{fs::File, io::Read, path::Path};

use anyhow::{Context, Result, ensure};
use clipper2_rust::{FillRule, PathsD, PointD, union_subjects_d};
use kurbo::{BezPath, PathEl, Point, Rect, Shape as _};
use manifold_rust::{cross_section::CrossSection, linalg::Vec2, manifold::Manifold};
use usvg::{Node, tiny_skia_path::PathSegment};

use crate::model::{Object, mesh_object};

const MM_PER_PX: f64 = 25.4 / 96.;
const MAX_BYTES: u64 = 25 * 1024 * 1024;
const MAX_POINTS: usize = 200_000;

pub struct Svg {
    pub name: String,
    art: Rect,
    artboard_center: Point,
    profiles: Vec<Profile>,
}

pub(crate) struct Profile {
    path: BezPath,
    rule: FillRule,
    filled: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Fill {
    Solid,
    InnerLine,
    OuterLine,
}

pub struct Settings {
    pub scale_percent: f64,
    pub height: f64,
    pub center_on_art: bool,
    pub fill: Fill,
    pub line_width: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scale_percent: 100.,
            height: 10.,
            center_on_art: false,
            fill: Fill::Solid,
            line_width: 1.,
        }
    }
}

impl Svg {
    pub fn open(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_BYTES, "SVG exceeds 25 MiB");
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        Self::parse(
            &name,
            std::str::from_utf8(&bytes).context("SVG must use UTF-8")?,
        )
    }

    fn parse(name: &str, text: &str) -> Result<Self> {
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let tree = usvg::Tree::from_str(text, &options).context("Invalid SVG")?;
        let mut profiles = Vec::new();
        collect(tree.root(), &mut profiles);
        let art = profiles
            .iter()
            .map(|p| p.path.bounding_box())
            .reduce(|bounds, next| bounds.union(next))
            .context("No usable vector outlines. Convert text or open strokes to filled paths.")?;
        Ok(Self {
            name: name.into(),
            art,
            artboard_center: Point::new(
                f64::from(tree.size().width()) / 2.,
                -f64::from(tree.size().height()) / 2.,
            ),
            profiles,
        })
    }

    pub fn dimensions(&self, scale_percent: f64) -> [f64; 2] {
        [self.art.width(), self.art.height()].map(|size| size * MM_PER_PX * scale_percent / 100.)
    }

    pub fn object(&self, settings: &Settings) -> Result<Object> {
        ensure!(
            (0.001..=100_000.).contains(&settings.scale_percent),
            "Scale must be 0.001–100,000%"
        );
        ensure!(
            (0.1..=10_000.).contains(&settings.height),
            "Height must be 0.1–10,000 mm"
        );
        if settings.fill != Fill::Solid {
            ensure!(
                (0.01..=1000.).contains(&settings.line_width),
                "Line width must be 0.01–1,000 mm"
            );
        }
        let scale = MM_PER_PX * settings.scale_percent / 100.;
        let center = if settings.center_on_art {
            self.art.center()
        } else {
            self.artboard_center
        };
        let [width, depth] = self.dimensions(settings.scale_percent);
        let margin = (self.art.center() - center) * scale;
        ensure!(
            width <= 10_000. && depth <= 10_000. && margin.x.abs() <= 1e5 && margin.y.abs() <= 1e5,
            "SVG is too large or far from the artboard center. Reduce Scale or center on Art."
        );

        let section = filled_section(&self.profiles, center, scale)?;
        ensure!(!section.is_empty(), "SVG has no area to extrude");
        let width = settings.line_width;
        let section = match settings.fill {
            Fill::Solid => section,
            Fill::InnerLine => section.difference(&section.offset_with_params(-width, 2, 2., 0)),
            Fill::OuterLine => section
                .offset_with_params(width, 2, 2., 0)
                .difference(&section),
        };
        let body = extrude(&section, settings.height);
        mesh_object(&self.name, body).context("Could not extrude SVG outlines")
    }
}

pub(crate) fn filled_section(
    profiles: &[Profile],
    center: Point,
    scale: f64,
) -> Result<CrossSection> {
    let mut points = 0;
    let mut polygons = Vec::new();
    // Resolve each profile's own fill rule before merging filled regions.
    for profile in profiles {
        let contours = profile.contours(center, scale, &mut points);
        ensure!(
            points <= MAX_POINTS,
            "Too many outline points. Simplify the outlines or reduce the size."
        );
        polygons.extend(
            union_subjects_d(&contours, profile.rule, 6)
                .iter()
                .map(|path| path.iter().map(|p| Vec2::new(p.x, p.y)).collect()),
        );
    }
    Ok(CrossSection::new(polygons))
}

pub(crate) fn extrude(section: &CrossSection, height: f64) -> Manifold {
    Manifold::extrude(&section.to_polygons(), height, 0, 0., Vec2::new(1., 1.))
}

fn collect(group: &usvg::Group, profiles: &mut Vec<Profile>) {
    if group.opacity().get() == 0. {
        return;
    }
    for node in group.children() {
        match node {
            Node::Group(group) => collect(group, profiles),
            Node::Path(path) if path.is_visible() => {
                if let Some(profile) = Profile::from_path(path) {
                    profiles.push(profile);
                }
            }
            _ => {}
        }
    }
}

impl Profile {
    pub(crate) fn nonzero(path: BezPath) -> Self {
        Self {
            path,
            rule: FillRule::NonZero,
            filled: true,
        }
    }

    fn from_path(path: &usvg::Path) -> Option<Self> {
        let fill = path.fill().filter(|fill| fill.opacity().get() > 0.);
        if fill.is_none()
            && !path
                .stroke()
                .is_some_and(|stroke| stroke.opacity().get() > 0.)
        {
            return None;
        }
        let transform = path.abs_transform();
        let convert = |mut point: usvg::tiny_skia_path::Point| {
            transform.map_point(&mut point);
            Point::new(f64::from(point.x), -f64::from(point.y))
        };
        let path: BezPath = path
            .data()
            .segments()
            .map(|segment| match segment {
                PathSegment::MoveTo(p) => PathEl::MoveTo(convert(p)),
                PathSegment::LineTo(p) => PathEl::LineTo(convert(p)),
                PathSegment::QuadTo(a, b) => PathEl::QuadTo(convert(a), convert(b)),
                PathSegment::CubicTo(a, b, c) => {
                    PathEl::CurveTo(convert(a), convert(b), convert(c))
                }
                PathSegment::Close => PathEl::ClosePath,
            })
            .collect();
        let filled = fill.is_some();
        if (!filled && !path.elements().contains(&PathEl::ClosePath))
            || path.bounding_box().area() <= 0.
        {
            return None;
        }
        let rule = match fill.map(usvg::Fill::rule) {
            Some(usvg::FillRule::NonZero) => FillRule::NonZero,
            _ => FillRule::EvenOdd,
        };
        Some(Self { path, rule, filled })
    }

    fn contours(&self, center: Point, scale: f64, points: &mut usize) -> PathsD {
        let mut contours = PathsD::new();
        let mut contour = Vec::new();
        let finish = |contours: &mut PathsD, contour: &mut Vec<PointD>, include: bool| {
            if include && contour.len() >= 3 {
                contours.push(std::mem::take(contour));
            }
            contour.clear();
        };
        kurbo::flatten(
            self.path.elements().iter().copied(),
            0.01 / scale,
            |element| {
                if *points > MAX_POINTS {
                    return;
                }
                match element {
                    PathEl::MoveTo(point) | PathEl::LineTo(point) => {
                        if matches!(element, PathEl::MoveTo(_)) {
                            finish(&mut contours, &mut contour, self.filled);
                        }
                        let point = (point - center) * scale;
                        contour.push(PointD::new(point.x, point.y));
                        *points += 1;
                    }
                    PathEl::ClosePath => finish(&mut contours, &mut contour, true),
                    _ => unreachable!("flatten returns only lines, moves and closes"),
                }
            },
        );
        finish(&mut contours, &mut contour, self.filled);
        contours
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;
    use crate::model::{self, Scene, Shape};

    fn mm_svg(content: &str) -> Svg {
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30">{content}</svg>"#
        );
        Svg::parse("Vector test", &source).unwrap()
    }

    fn near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 0.015, "{actual} vs {expected}");
    }

    #[test]
    fn svg_uses_real_units_scale_centers_and_nested_transforms() {
        let art = mm_svg(r#"<g transform="translate(4 7)"><rect width="10" height="5"/></g>"#);
        let mut settings = Settings {
            scale_percent: 200.,
            height: 3.,
            ..Default::default()
        };
        let body = art.object(&settings).unwrap().solid().unwrap();
        let bbox = body.bounding_box();
        near(bbox.min.x, -32.);
        near(bbox.max.x, -12.);
        near(bbox.min.y, 6.);
        near(bbox.max.y, 16.);
        near(bbox.min.z, 0.);
        near(bbox.max.z, 3.);
        settings.center_on_art = true;
        let body = art.object(&settings).unwrap().solid().unwrap();
        let bbox = body.bounding_box();
        near(bbox.min.x, -10.);
        near(bbox.max.y, 5.);
    }

    #[test]
    fn svg_keeps_compound_holes_and_exports_watertight_cuts() {
        let art = mm_svg(r#"<path fill-rule="evenodd" d="M5 5h20v20H5z M10 10h10v10H10z"/>"#);
        let mut cutter = art
            .object(&Settings {
                center_on_art: true,
                ..Default::default()
            })
            .unwrap();
        near(cutter.solid().unwrap().volume(), 3000.);
        cutter.position = [0., 0., -1.];
        cutter.hole = true;
        let plate = Object::new(
            Shape::Box {
                size: [30., 30., 8.],
            },
            [0.; 3],
        );
        let mut scene = Scene::default();
        scene
            .objects
            .push(model::group(vec![plate, cutter]).unwrap());
        near(scene.objects[0].solid().unwrap().volume(), 4800.);
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("svg-cut.workplane");
        let stl = directory.path().join("svg-cut.stl");
        model::save(&scene, &project).unwrap();
        let reopened = model::open(&project).unwrap();
        assert_eq!(scene, reopened);
        model::export(&reopened, &stl).unwrap();
        near(
            model::import(&stl).unwrap().solid().unwrap().volume(),
            4800.,
        );
    }

    #[test]
    fn svg_flattens_curves_and_builds_inner_and_outer_lines() {
        let circle = mm_svg(r#"<circle cx="20" cy="15" r="5"/>"#);
        let circle = circle
            .object(&Settings {
                height: 1.,
                ..Default::default()
            })
            .unwrap()
            .solid()
            .unwrap();
        assert!((circle.volume() - std::f64::consts::PI * 25.).abs() < 0.4);
        let art =
            mm_svg(r#"<rect x="15" y="10" width="10" height="10" fill="none" stroke="black"/>"#);
        let mut settings = Settings {
            height: 1.,
            fill: Fill::InnerLine,
            ..Default::default()
        };
        near(
            art.object(&settings).unwrap().solid().unwrap().volume(),
            36.,
        );
        settings.fill = Fill::OuterLine;
        near(
            art.object(&settings).unwrap().solid().unwrap().volume(),
            44.,
        );
    }

    #[test]
    fn svg_ignores_raster_references_and_rejects_empty_art() {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><image href="file:///private/missing.png" width="40" height="40"/><text x="5" y="15">ABC</text><path fill="none" stroke="red" d="M0 0L40 40"/></svg>"#;
        assert!(Svg::parse("unsupported", source).is_err());
        let art = mm_svg(
            r#"<rect width="10" height="10"/><rect visibility="hidden" x="20" y="20" width="10" height="10"/>"#,
        );
        let body = art
            .object(&Settings {
                center_on_art: true,
                ..Default::default()
            })
            .unwrap()
            .solid()
            .unwrap();
        let bbox = body.bounding_box();
        let min = DVec3::new(bbox.min.x, bbox.min.y, bbox.min.z);
        assert!(min.distance(DVec3::new(-5., -5., 0.)) < 0.001);
    }
}
