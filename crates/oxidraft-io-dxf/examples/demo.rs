//! Writes a small sample drawing: `cargo run -p oxidraft-io-dxf --example demo -- demo.dxf`

use oxidraft_geom::Point;
use oxidraft_model::{Attach, Color, Document, Ellipse, Geometry, HatchPattern, Layer, Lineweight, Spline, Vertex};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "demo.dxf".into());

    let mut doc = Document::new();
    doc.add_layer(Layer::new("Walls", 7));
    doc.add_layer(Layer::new("Doors", 2));
    doc.add_layer(Layer::new("Columns", 1));

    let wall = |doc: &mut Document, a: (f64, f64), b: (f64, f64)| {
        let g = Geometry::Line { start: Point::new(a.0, a.1), end: Point::new(b.0, b.1) };
        doc.add_on_layer(g, "Walls", Color::ByLayer);
    };
    for (a, b) in [((0.0, 0.0), (100.0, 0.0)), ((100.0, 0.0), (100.0, 60.0)), ((100.0, 60.0), (0.0, 60.0))] {
        wall(&mut doc, a, b);
    }
    wall(&mut doc, (0.0, 60.0), (0.0, 35.0));
    wall(&mut doc, (0.0, 25.0), (0.0, 0.0));
    wall(&mut doc, (60.0, 0.0), (60.0, 60.0));

    doc.add_on_layer(
        Geometry::Line { start: Point::new(0.0, 25.0), end: Point::new(10.0, 25.0) },
        "Doors",
        Color::ByLayer,
    );
    for (x, y) in [(20.0, 20.0), (40.0, 20.0), (20.0, 40.0), (40.0, 40.0), (80.0, 30.0)] {
        doc.add_on_layer(Geometry::Circle { center: Point::new(x, y), radius: 3.0 }, "Columns", Color::ByLayer);
    }
    // Door swing and a table with rounded corners.
    doc.add_on_layer(
        Geometry::Arc { center: Point::new(0.0, 25.0), radius: 10.0, start_angle: 0.0, end_angle: 90.0 },
        "Doors",
        Color::ByLayer,
    );
    let b = (22.5f64).to_radians().tan();
    let table = [
        (72.0, 40.0, 0.0),
        (88.0, 40.0, b),
        (90.0, 42.0, 0.0),
        (90.0, 50.0, b),
        (88.0, 52.0, 0.0),
        (72.0, 52.0, b),
        (70.0, 50.0, 0.0),
        (70.0, 42.0, b),
    ];
    doc.add_on_layer(
        Geometry::Polyline {
            vertices: table.iter().map(|&(x, y, b)| Vertex::new(Point::new(x, y), b)).collect(),
            closed: true,
        },
        "0",
        Color::Index(4),
    );

    // Annotation: a title, overall dimensions, a leader, and the right room hatched
    // around the table and column.
    doc.add(Geometry::Text {
        look: Default::default(),
        position: Point::new(0.0, 80.0),
        height: 4.0,
        rotation: 0.0,
        width: 0.0,
        attach: Attach::TopLeft,
        content: "GROUND FLOOR PLAN".into(),
    });
    for (p1, p2, line, rotation) in [
        (Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(50.0, -9.0), 0.0),
        (Point::new(100.0, 0.0), Point::new(100.0, 60.0), Point::new(109.0, 30.0), 90.0),
        (Point::new(0.0, 60.0), Point::new(60.0, 60.0), Point::new(30.0, 66.0), 0.0),
    ] {
        doc.add(Geometry::Dimension {
            extra: Default::default(),
            p1,
            p2,
            line,
            rotation,
            aligned: false,
            text: None,
            scale: 1.0,
        });
    }
    doc.add(Geometry::Leader {
        more: Vec::new(),
        blocks: None,
        points: vec![Point::new(82.2, 32.2), Point::new(92.0, 42.0)],
        content: "CONCRETE COLUMN".into(),
        scale: 1.0,
        arrow: None,
    });
    if let Some(loops) = oxidraft_model::boundary::boundary_at(&doc, Point::new(65.0, 10.0)) {
        doc.add_on_layer(
            Geometry::Hatch {
                origin: Default::default(),
                loops,
                pattern: HatchPattern::Ansi31,
                scale: 1.5,
                angle: 0.0,
            },
            "Hatch",
            Color::Index(8),
        );
    }

    // A center line on its own layer, heavier walls, and a solid-filled slab.
    let mut axes = Layer::new("Axes", 1);
    axes.linetype = "CENTER".into();
    doc.add_layer(axes);
    doc.add_on_layer(
        Geometry::Line { start: Point::new(30.0, -15.0), end: Point::new(30.0, 75.0) },
        "Axes",
        Color::ByLayer,
    );
    if let Some(mut walls) = doc.layer("Walls").cloned() {
        walls.lineweight = Lineweight::Hundredths(50);
        doc.update_layer(walls);
    }
    let slab: Vec<Vertex> = [(70.0, 45.0), (95.0, 45.0), (95.0, 55.0), (70.0, 55.0)]
        .iter()
        .map(|&(x, y)| Vertex::at(Point::new(x, y)))
        .collect();
    doc.add_on_layer(
        Geometry::Hatch {
            origin: Default::default(),
            loops: vec![slab],
            pattern: HatchPattern::Solid,
            scale: 1.0,
            angle: 0.0,
        },
        "Hatch",
        Color::Index(9),
    );
    doc.add(Geometry::AngularDimension {
        style: None,
        vertex: Point::new(60.0, 0.0),
        p1: Point::new(100.0, 0.0),
        p2: Point::new(60.0, 60.0),
        arc: Point::new(75.0, 15.0),
        text: None,
        scale: 1.0,
    });
    // Survey points along the bottom wall, drawn as circled crosses.
    doc.set_point_style(35, 1.5);
    for x in [20.0, 40.0, 80.0] {
        doc.add(Geometry::Point { position: Point::new(x, 0.0) });
    }

    // A pond, a path and a hedge outside the walls; a construction line
    // through the corner; a cloud round the slab.
    doc.add(Geometry::Ellipse(Ellipse::full(Point::new(130.0, 30.0), Point::new(14.0, 4.0), 0.55)));
    doc.add(Geometry::Ellipse(Ellipse {
        center: Point::new(130.0, 30.0),
        major: Point::new(18.0, 0.0),
        ratio: 0.6,
        start: 200.0,
        end: 340.0,
    }));
    let path_points = [(110.0, -10.0), (125.0, 5.0), (140.0, -5.0), (155.0, 10.0)].map(|(x, y)| Point::new(x, y));
    if let Some(s) = Spline::through(&path_points, false) {
        doc.add(Geometry::Spline(s));
    }
    let hedge = [(108.0, 50.0), (150.0, 48.0), (152.0, 70.0), (110.0, 72.0)].map(|(x, y)| Point::new(x, y));
    if let Some(s) = Spline::from_control(&hedge, true) {
        doc.add(Geometry::Spline(s));
    }
    doc.add(Geometry::Xline { base: Point::new(0.0, 0.0), direction: Point::new(1.0, 1.0) });
    doc.add(Geometry::Ray { base: Point::new(100.0, 60.0), direction: Point::new(1.0, 0.2) });
    doc.add(Geometry::Polyline {
        vertices: vec![
            Vertex::new(Point::new(125.0, 80.0), 1.0).with_widths(1.0, 1.0),
            Vertex::new(Point::new(129.0, 80.0), 1.0).with_widths(1.0, 1.0),
        ],
        closed: true,
    });
    doc.add(Geometry::Polyline {
        vertices: vec![Vertex::at(Point::new(110.0, 85.0)).with_widths(0.0, 3.0), Vertex::at(Point::new(150.0, 85.0))],
        closed: false,
    });

    oxidraft_io_dxf::save_file(&doc, &path)?;
    println!("Wrote {path} ({} objects)", doc.len());
    Ok(())
}
