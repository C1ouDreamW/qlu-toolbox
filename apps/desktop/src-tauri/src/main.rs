#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod crypto;
mod diagnostics;
mod identity;
mod network;
mod school_api;
mod school_window;
mod session_vault;
mod storage;
mod workbook;

use identity::{AppPaths, BuildInfo, Channel};
use tauri::{webview::NewWindowResponse, Manager, Url, WebviewWindowBuilder};

fn main() {
    if let Err(error) = run() {
        eprintln!("LumaTile 启动失败：{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let info = BuildInfo::load()?;
    let bridge_version = identity::bridge_version(identity::MIGRATION_POLICY)?;
    let context = tauri::generate_context!();
    if info.application_id != context.config().identifier
        || Some(&info.product_name) != context.config().product_name.as_ref()
        || info.bundle_version() != context.package_info().version.to_string()
        || (tauri::is_dev() && info.channel != Channel::Debug)
    {
        return Err("原生应用包与桌面构建元数据不一致".into());
    }
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == "--build-info") {
        let mut metadata: serde_json::Value = serde_json::from_str(identity::PREPARED_BUILD)?;
        metadata["bridgeVersion"] = serde_json::json!(bridge_version);
        if let Some(output) = args.next() {
            use std::io::Write;
            let mut file = std::fs::File::create_new(output)?;
            writeln!(file, "{metadata}")?;
        } else {
            println!("{metadata}");
        }
        return Ok(());
    }

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::desktop_invoke,
            commands::desktop_diagnostics,
            commands::clear_school_login,
            commands::desktop_network
        ])
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(main) = app.get_webview_window("main") {
                let _ = main.unminimize();
                let _ = main.set_focus();
            }
        }))
        .setup(move |app| {
            #[cfg(debug_assertions)]
            if let Some((mode, args)) = parse_school_rehearsal() {
                start_school_rehearsal(app, &mode, &args)?;
                return Ok(());
            }
            let ui_rehearsal =
                cfg!(debug_assertions) && std::env::args().any(|arg| arg == "--ui-rehearsal");
            #[cfg(debug_assertions)]
            let paths = if ui_rehearsal {
                let temp = tempfile::Builder::new().prefix("lumatile-ui-").tempdir()?;
                let paths = AppPaths::from_roots(temp.path().into(), temp.path().into(), "test");
                app.manage(temp);
                paths
            } else {
                AppPaths::discover(&info)?
            };
            #[cfg(not(debug_assertions))]
            let paths = AppPaths::discover(&info)?;
            let state = commands::Desktop::new(paths, info, ui_rehearsal)?;
            let webview_data = state.paths.data_dir.join("webview");
            let title = state.info.product_name.clone();
            let sink = state.diagnostics.clone();
            let prior = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                use diagnostics::{Environment, ErrorCode, Module, Outcome, Record, Runtime, Stage};
                let mut record = Record::new(uuid::Uuid::new_v4().to_string(), Module::Runtime, Stage::Apply, Outcome::Exception);
                record.error_code = Some(ErrorCode::Unexpected);
                record.environment = Some(Environment { runtime: Some(Runtime::Native), ..Environment::default() });
                sink.record(record);
                prior(info);
            }));
            let startup = uuid::Uuid::new_v4().to_string();
            state.diagnostics.record(diagnostics::Record::new(&startup, diagnostics::Module::App, diagnostics::Stage::Startup, diagnostics::Outcome::Started));
            app.manage(state);
            let config = &app.config().app.windows[0];
            let dev_url = app.config().build.dev_url.clone();
            let window = WebviewWindowBuilder::from_config(app, config)?
                .title(&title)
                .data_directory(webview_data)
                .incognito(ui_rehearsal)
                .on_navigation(move |url| main_navigation_allowed(url, dev_url.as_ref()))
                .on_new_window(|_, _| NewWindowResponse::Deny);
            #[cfg(target_os = "macos")]
            let window = window
                .incognito(ui_rehearsal || !school_window::mac_named_web_stores())
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true)
                .traffic_light_position(tauri::LogicalPosition::new(14.0, 12.0));
            #[cfg(target_os = "windows")]
            let window = window.decorations(false);
            let loaded = window.build();
            let mut event = diagnostics::Record::new(startup, diagnostics::Module::App, diagnostics::Stage::Startup,
                if loaded.is_ok() { diagnostics::Outcome::Succeeded } else { diagnostics::Outcome::Failed });
            if loaded.is_err() { event.error_code = Some(diagnostics::ErrorCode::Unexpected); }
            app.state::<commands::Desktop>().diagnostics.record(event);
            loaded?;
            Ok(())
        })
        .run(context)?;
    Ok(())
}

#[cfg(debug_assertions)]
fn parse_school_rehearsal() -> Option<(String, Vec<String>)> {
    let mut args = std::env::args()
        .skip(1)
        .skip_while(|arg| arg != "--school-rehearsal");
    args.next()?;
    Some((args.next().unwrap_or_default(), args.collect()))
}

#[cfg(debug_assertions)]
fn start_school_rehearsal(
    app: &tauri::App,
    mode: &str,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::Builder::new()
        .prefix("lumatile-rehearsal-")
        .tempdir()?;
    let paths = AppPaths::from_roots(temp.path().into(), temp.path().into(), "test");
    let request = match (mode, args) {
        ("schedule", []) => school_window::Request::Schedule(school_window::ScheduleOptions::default()),
        ("credit", []) => school_window::Request::Credit,
        ("grade", [academic_year, semester]) => {
            school_window::Request::Grade(school_window::GradeOptions {
                academic_year: academic_year.clone(),
                semester: semester.clone(),
                output_dir: temp.path().into(),
            })
        }
        _ => {
            return Err(
                "用法：--school-rehearsal schedule | credit | grade <学年> <3 或 12>".into(),
            )
        }
    };
    let task_store = storage::TaskStore::open(&paths)?;
    let info = BuildInfo::load()?;
    let crypto = crypto::CryptoBox::open(&paths, &info, true)?;
    let vault = session_vault::SessionVault::new(&paths, crypto.clone());
    school_window::start(app.handle(), &paths, task_store, vault, crypto, request, false)?;
    app.manage(temp);
    Ok(())
}

fn main_navigation_allowed(url: &Url, dev_url: Option<&Url>) -> bool {
    if tauri::is_dev() {
        return dev_url.is_some_and(|dev| url.origin() == dev.origin());
    }
    #[cfg(target_os = "windows")]
    return url.scheme() == "http"
        && url.host_str() == Some("tauri.localhost")
        && url.port().is_none();
    #[cfg(not(target_os = "windows"))]
    return url.scheme() == "tauri" && url.host_str() == Some("localhost") && url.port().is_none();
}
