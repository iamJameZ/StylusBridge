//! Diagrams described in Mermaid, as they're drawn.

use excalidraw_rs::diagram::draw;
use excalidraw_rs::editor::global_points;
use excalidraw_rs::mermaid::parse;
use excalidraw_rs::model::*;
use excalidraw_rs::{color, raster, shape};

/// Draws it, and keeps a picture of it when asked to.
fn drawn(name: &str, source: &str) -> Scene {
    let d = parse(source).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let s = draw(&d);
    // nothing in it is taken for granted, whatever is left out
    let lines: Vec<&str> = source.lines().collect();
    for i in 1..lines.len() {
        let some: Vec<&str> = lines.iter().enumerate().filter(|l| l.0 != i).map(|l| *l.1).collect();
        if let Ok(d) = parse(&some.join("\n")) {
            draw(&d);
        }
    }
    if let Ok(dir) = std::env::var("PICTURES") {
        let images = raster::Images::default();
        let cx = raster::Context { dark: false, canvas: "#ffffff", files: &s.files, images: &images };
        let b = raster::drawn_bounds(&s.elements, &cx).expand(20.0);
        let k = (1500.0 / b.width().max(b.height())).min(1.5);
        let p = raster::render_scene(&s.elements, b, k, Some(color::resolve("#ffffff", false)), &cx).unwrap();
        p.save_png(format!("{dir}/{name}.png")).unwrap();
    }
    // whatever is attached is there, and knows of it
    let has = |id: &str| s.elements.iter().any(|e| e.id == id);
    for e in &s.elements {
        assert!([&e.start_binding, &e.end_binding].into_iter().flatten().all(|b| has(&b.element_id)), "{name}");
        assert!(e.bound_elements.iter().flatten().all(|b| has(&b.id)), "{name}");
        assert!([e.x, e.y, e.width, e.height].iter().all(|v| v.is_finite()), "{name}");
    }
    s
}

/// The shape with this text in it.
fn with_text<'a>(s: &'a Scene, text: &str) -> &'a Element {
    let t = s.elements.iter().find(|e| e.is_text() && e.source_text() == text).unwrap_or_else(|| panic!("no {text}"));
    let c = t.container_id.as_deref().unwrap_or_else(|| panic!("{text} is loose"));
    s.elements.iter().find(|e| e.id == c).unwrap()
}

/// No box overlaps another one, unless it's inside, and no arrow crosses one it isn't attached to.
fn is_clear(name: &str, s: &Scene) {
    let labelled: Vec<&Element> = s
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Rectangle | Kind::Diamond | Kind::Ellipse) && e.bound_text_id().is_some())
        .map(|e| &**e)
        .collect();
    for (i, a) in labelled.iter().enumerate() {
        for b in &labelled[i + 1..] {
            let (x, y) = (shape::scene_bounds(a), shape::scene_bounds(b));
            assert!(!x.intersects(&y) || x.contains_bounds(&y) || y.contains_bounds(&x), "{name}: {} and {}", a.id, b.id);
        }
    }
    for arrow in s.elements.iter().filter(|e| e.kind == Kind::Arrow) {
        let ends: Vec<&str> = [&arrow.start_binding, &arrow.end_binding].into_iter().flatten().map(|b| b.element_id.as_str()).collect();
        let pts = global_points(arrow);
        for b in labelled.iter().filter(|b| !ends.contains(&b.id.as_str())) {
            let bounds = shape::scene_bounds(b);
            // those they're in are crossed on the way out
            let around = [pts[0], pts[pts.len() - 1]].iter().any(|p| bounds.contains(*p));
            let hit = pts.windows(2).any(|w| excalidraw_rs::layout::crosses(w[0], w[1], &bounds));
            let text = b.bound_text_id().and_then(|t| s.elements.iter().find(|e| e.id == t)).map(|t| t.source_text());
            assert!(around || !hit, "{name}: an arrow crosses {text:?}");
        }
    }
}

const SHOP: &str = "---\ntitle: Online shop\n---\nflowchart TD\n
    user([Customer]) --> web[Web app]\n    user --> app(Mobile app)\n
    subgraph edge [Edge]\n        web --> cdn{{CDN}}\n        gateway[API gateway]\n    end\n
    web -->|HTTPS| gateway\n    app -->|HTTPS| gateway\n
    subgraph services [Services]\n        auth[Sign-in service]\n        orders[Order service]\n        pay[[Payment service]]\n        stock[Stock service]\n
        orders -->|reserve| stock\n        orders -->|charge| pay\n    end\n
    gateway --> auth\n    gateway --> orders\n
    subgraph data [Data]\n        users[(Users)]\n        shop[(Orders and stock)]\n        queue>Event queue]\n    end\n
    auth --> users\n    orders --> shop\n    stock --> shop\n    pay -.->|paid| queue\n    queue -.-> mail[Email worker]\n
    pay ==> bank{Bank approves?}\n    bank -->|no| fail((Order fails))\n    bank -->|yes| done(((Order ships)))\n
    classDef client fill:#a5d8ff,stroke:#1971c2\n    classDef service fill:#b2f2bb,stroke:#2f9e44\n    classDef store fill:#ffec99,stroke:#f08c00\n    classDef bad fill:#ffc9c9,stroke:#e03131\n
    class user,web,app client\n    class auth,orders,pay,stock,gateway service\n    class users,shop,queue store\n    class fail bad";

#[test]
fn flowcharts_with_groups() {
    let s = drawn("flow-down", SHOP);
    is_clear("flow-down", &s);
    assert_eq!(s.elements.iter().filter(|e| e.kind == Kind::Arrow).count(), 17);
    let (services, orders) = (with_text(&s, "Services"), with_text(&s, "Order service"));
    assert!(shape::scene_bounds(services).contains_bounds(&shape::scene_bounds(orders)));
    assert_eq!((orders.background_color.as_str(), orders.stroke_color.as_str()), ("#b2f2bb", "#2f9e44"));
    // they move together
    assert_eq!(services.group_ids, orders.group_ids);
    let s = drawn("flow-right", &SHOP.replace("flowchart TD", "flowchart LR"));
    is_clear("flow-right", &s);
}

#[test]
fn loops_and_groups_in_groups() {
    let s = drawn(
        "nested",
        "flowchart TB\nA[Start] --> B\nsubgraph out [Build]\n subgraph in [Compile]\n B[Parse] --> C[Check] --> D[Emit]\n C --> B\n end\n D --> E[Link]\nend\nE --> F{Tests pass?}\nF -->|no, fix it| B\nF -->|yes| G[Release]\nA --> G\nG --> G\nin --> H[Cache]\n\
         subgraph lr [Sideways]\n direction LR\n x --> y --> z\nend",
    );
    is_clear("nested", &s);
    // there and back are two lines
    let (parse, check) = (&with_text(&s, "Parse").id, &with_text(&s, "Check").id);
    let joins = |e: &&std::sync::Arc<Element>, a: &str, b: &str| {
        let at = |x: &Option<Binding>, id: &str| x.as_ref().is_some_and(|b| b.element_id == id);
        at(&e.start_binding, a) && at(&e.end_binding, b)
    };
    let there = s.elements.iter().find(|e| joins(e, parse, check)).unwrap();
    let back = s.elements.iter().find(|e| joins(e, check, parse)).unwrap();
    assert!(there.points.len() + back.points.len() > 4);
    let (x, z) = (with_text(&s, "x"), with_text(&s, "z"));
    assert!((x.y - z.y).abs() < 1.0 && x.x < z.x);
}

#[test]
fn states_classes_entities_and_mind_maps() {
    let s = drawn(
        "states",
        "stateDiagram-v2\n[*] --> Idle\nIdle --> Running : start\nstate Running {\n [*] --> Loading\n Loading --> Working : loaded\n Working --> [*]\n}\nRunning --> Paused : pause\nPaused --> Running : resume\nRunning --> Failed : error\nFailed --> Idle : reset\nstate check <<choice>>\nRunning --> check : finish\ncheck --> Idle : more to do\ncheck --> [*] : all done\nnote right of Paused : Keeps its place<br/>for a day",
    );
    is_clear("states", &s);
    let s = drawn(
        "classes",
        "classDiagram\nclass Shape {\n <<interface>>\n +area() float\n +draw(Canvas c)\n}\nclass Circle {\n -float radius\n +area() float\n}\nclass Square {\n -float side\n +area() float\n +resize(float by)\n}\nclass Canvas {\n +List~Shape~ shapes\n +add(Shape s)\n +render()\n}\nShape <|.. Circle\nShape <|.. Square\nCanvas \"1\" o-- \"many\" Shape : holds\nCanvas --> Renderer : uses\nclass Renderer",
    );
    assert_eq!(s.elements.iter().filter(|e| e.kind == Kind::Arrow).count(), 4);
    let s = drawn(
        "entities",
        "erDiagram\nCUSTOMER ||--o{ ORDER : places\nORDER ||--|{ LINE_ITEM : contains\nPRODUCT ||--o{ LINE_ITEM : \"is in\"\nCUSTOMER {\n int id PK\n string name\n string email UK\n}\nORDER {\n int id PK\n int customer_id FK\n date placed_at\n}\nLINE_ITEM {\n int order_id FK\n int product_id FK\n int quantity\n}\nPRODUCT {\n int id PK\n string title\n money price\n}\nCUSTOMER }o--o| COUNTRY : \"lives in\"",
    );
    assert!(s.elements.iter().any(|e| e.end_arrowhead.as_deref() == Some("cardinality_zero_or_many")));
    let s = drawn(
        "mindmap",
        "mindmap\n root((Learn guitar))\n  Basics\n   Tuning\n   Holding a pick\n   Reading tabs\n  Chords\n   Open chords\n   Barre chords\n  Songs\n   Three chord songs\n   Fingerstyle\n  Practice\n   15 minutes a day\n   Metronome",
    );
    is_clear("mindmap", &s);
}

#[test]
fn sequences() {
    let s = drawn(
        "sequence",
        "sequenceDiagram\nautonumber\ntitle Signing in\nactor U as User\nparticipant W as Web app\nparticipant A as Auth service\nparticipant D as Database\nU->>+W: Enter email and password\nW->>+A: POST /login\nA->>+D: Find the user by email\nD-->>-A: The user, with the password's hash\nA->>A: Compare the hashes\nalt the password is right\nA-->>W: A token\nW-->>U: The home page\nelse it's wrong\nloop up to 5 times\nA-->>W: 401\nW-->>U: Try again\nend\nNote over A,D: The account is locked for 15 minutes after 5 tries\nend\ndeactivate A\nW->>-U: Bye\nNote right of D: Backed up every night",
    );
    let lines = s.elements.iter().filter(|e| e.kind == Kind::Arrow).map(|e| global_points(e));
    let ends: Vec<f64> = lines.filter(|l| l.len() == 2).map(|l| l[0][1]).collect();
    assert_eq!(ends.len(), 9);
    assert!(ends.windows(2).all(|w| w[1] > w[0] + 20.0), "from top to bottom: {ends:?}");
}
