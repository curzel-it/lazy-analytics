use lazy_analytics::{open, AdminCheck, DashboardConfig, Forward, Server, Token};

const USAGE: &str = "lazy-analytics --db <sqlite:///path.db> (--admin-url <http://host/check> | --admin-token <secret>) [--listen 127.0.0.1:8095] [--title Analytics] [--token-key <localStorage key>] [--retention-days <n>]

Keeps analytics_* tables in the database and serves the dashboard at /, events at POST /api/events and
the admin-only report at GET /api/report. A caller is an admin when --admin-url answers 200 to their
Authorization and Cookie headers, or with --admin-token when they send Authorization: Bearer <secret>.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        let env = format!("LAZY_ANALYTICS_{}", flag.trim_start_matches("--").replace('-', "_").to_uppercase());
        args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1).cloned()).or_else(|| std::env::var(env).ok())
    };
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return;
    }
    let remember = value("--admin-token").is_some();
    let admin: Option<Box<dyn AdminCheck>> = match (value("--admin-url"), value("--admin-token")) {
        (Some(url), None) => Some(Box::new(Forward { url })),
        (None, Some(secret)) if secret.len() >= 24 => Some(Box::new(Token { secret })),
        (None, Some(_)) => {
            eprintln!("[analytics] --admin-token needs at least 24 characters");
            std::process::exit(2);
        }
        _ => None,
    };
    let (Some(db), Some(admin)) = (value("--db"), admin) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let store = open(&db).unwrap_or_else(|error| {
        eprintln!("[analytics] cannot open {db}: {error}");
        std::process::exit(1);
    });
    let mut server = Server::new(store, move |request: &lazy_analytics::Request| admin.is_admin(request));
    server.dashboard = DashboardConfig { title: value("--title").unwrap_or_else(|| "Analytics".into()), token_key: value("--token-key"), remember };
    server.retention_days = value("--retention-days").and_then(|d| d.parse().ok());
    let listen = value("--listen").unwrap_or_else(|| "127.0.0.1:8095".into());
    eprintln!("[analytics] http://{listen}/");
    if let Err(error) = server.listen(&listen) {
        eprintln!("[analytics] {error}");
        std::process::exit(1);
    }
}
