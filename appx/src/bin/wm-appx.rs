//! wm-appx: MSIX/AppX 패키지를 Wine prefix 에 설치한다.
//!
//! ```text
//! wm-appx info <파일>                       패키지·번들 내용 보기 (prefix 를 건드리지 않음)
//! wm-appx install [옵션] <파일>...           풀고 .reg 를 만든다 (regedit /S 로 가져올 것)
//! wm-appx list [--prefix P]                 설치된 패키지와 빠진 의존 패키지
//! wm-appx remove [옵션] <FullName>...        지우고 삭제용 .reg 를 만든다
//! wm-appx run [--prefix P] <앱> [인자...]   패키지 그래프를 붙여 $WIKU_WINE(없으면 wine)으로 실행
//! wm-appx env [--prefix P] <앱>             run 이 넘길 환경 변수만 출력
//!   <앱>: 이름, family, full name, 또는 <family>!<AppId>
//! wm-appx pri <resources.pri> [팩.pri...]   PRI 내용 출력 (PriTools PriInfo 와 같은 형식), 체크섬 검사,
//!                                           리소스 팩을 주면 본 스키마로 경로를 붙여 출력
//! wm-appx publisher-id <Publisher>          게시자 ID 계산
//!
//! 옵션: --prefix P (기본 $WINEPREFIX)  --reg 파일 (기본 <prefix>/wm-appx.reg)
//!       --lang ko-KR,en-US (번들의 언어 패키지 고르기)  --force (이미 있어도 다시 풀기)
//! ```

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use wm_appx::install::{self, Options};
use wm_appx::manifest::{ClassServer, Manifest};
use wm_appx::registry::RegFile;
use wm_appx::{archive, bundle, graph, identity, manifest, pri};

type Result<T> = install::Result<T>;

struct Args {
    prefix: Option<PathBuf>,
    reg: Option<PathBuf>,
    langs: Vec<String>,
    force: bool,
    rest: Vec<String>,
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Args> {
    let mut a = Args { prefix: None, reg: None, langs: vec!["ko-KR".into(), "en-US".into()], force: false, rest: vec![] };
    let mut it = args;
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} 다음에 값이 필요함"));
        match arg.as_str() {
            "--prefix" => a.prefix = Some(value("--prefix")?.into()),
            "--reg" => a.reg = Some(value("--reg")?.into()),
            "--lang" => a.langs = value("--lang")?.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            "--force" => a.force = true,
            // 이 뒤는 앱에 그대로 넘긴다 (wm-appx run <앱> -- --옵션)
            "--" => {
                a.rest.extend(it.by_ref());
                break;
            }
            s if s.starts_with("--") => return Err(format!("모르는 옵션: {s}").into()),
            _ => a.rest.push(arg),
        }
    }
    Ok(a)
}

fn prefix_of(a: &Args) -> Result<PathBuf> {
    match &a.prefix {
        Some(p) => Ok(p.clone()),
        None => std::env::var_os("WINEPREFIX").map(PathBuf::from).ok_or_else(|| "--prefix 나 WINEPREFIX 가 필요함".into()),
    }
}

fn write_reg(a: &Args, prefix: &Path, reg: &RegFile) -> Result<()> {
    let path = a.reg.clone().unwrap_or_else(|| prefix.join("wm-appx.reg"));
    std::fs::write(&path, reg.to_bytes())?;
    println!("reg: {}", path.display());
    Ok(())
}

fn print_manifest(m: &Manifest, indent: &str) {
    let kind = if m.framework {
        "프레임워크"
    } else if m.resource_package || !m.id.resource_id.is_empty() {
        "리소스"
    } else {
        "앱"
    };
    println!("{indent}{} ({kind})", m.id.full_name());
    println!("{indent}  family: {}", m.id.family_name());
    if let Some(n) = &m.display_name {
        println!("{indent}  이름: {n}");
    }
    for (name, min) in &m.target_device_families {
        println!("{indent}  대상: {name} {min}");
    }
    for d in &m.dependencies {
        println!("{indent}  의존: {} >= {}", d.family_name(), d.min_version);
    }
    if !m.capabilities.is_empty() {
        println!("{indent}  권한: {}", m.capabilities.join(", "));
    }
    for app in &m.applications {
        let model = if app.is_full_trust() { "Win32(full trust)" } else { "UWP" };
        println!(
            "{indent}  앱 {}: {} [{model}, EntryPoint={}]",
            app.id,
            app.executable.as_deref().unwrap_or("-"),
            app.entry_point.as_deref().unwrap_or("-")
        );
        if !app.execution_aliases.is_empty() {
            println!("{indent}    별칭: {}", app.execution_aliases.join(", "));
        }
    }
    let inproc = m.activatable_classes.iter().filter(|c| matches!(c.server, ClassServer::InProcess { .. })).count();
    let outproc = m.activatable_classes.len() - inproc;
    if !m.activatable_classes.is_empty() {
        println!("{indent}  WinRT 클래스: in-proc {inproc}, out-of-proc {outproc}");
    }
}

fn info(path: &Path, langs: &[String]) -> Result<()> {
    let mut zip = archive::open(path)?;
    if let Some(xml) = archive::read_text(&mut zip, "AppxMetadata/AppxBundleManifest.xml")? {
        let b = bundle::parse(&xml)?;
        println!("번들 {} {} ({})", b.name, b.version, identity::publisher_id(&b.publisher));
        let chosen = bundle::select(&b, langs).unwrap_or_default();
        for p in &b.packages {
            let mark = if chosen.iter().any(|c| c.file_name == p.file_name) { "*" } else { " " };
            let kind = if p.application { "application" } else { "resource" };
            println!(" {mark} {} [{kind}, {}] {}", p.file_name, p.arch.as_str(), p.resource_id);
        }
        println!("(* = 설치할 것, 언어 {})", langs.join(","));
        for p in chosen {
            let tmp = std::env::temp_dir().join(format!("wm-appx-info-{}.msix", std::process::id()));
            archive::extract_entry(&mut zip, &p.file_name, &tmp)?;
            let result = (|| -> Result<()> {
                let mut inner = archive::open(&tmp)?;
                let xml = archive::read_text(&mut inner, "AppxManifest.xml")?.ok_or("AppxManifest.xml 이 없음")?;
                print_manifest(&manifest::parse(&xml)?, "  ");
                Ok(())
            })();
            let _ = std::fs::remove_file(&tmp);
            result?;
        }
        return Ok(());
    }
    let xml = archive::read_text(&mut zip, "AppxManifest.xml")?.ok_or("AppxManifest.xml 이 없음 (MSIX/AppX 패키지가 아님)")?;
    print_manifest(&manifest::parse(&xml)?, "");
    Ok(())
}

fn run() -> Result<()> {
    let mut argv = std::env::args().skip(1);
    let cmd = argv.next().unwrap_or_default();
    let a = parse_args(argv)?;
    match cmd.as_str() {
        "info" => {
            if a.rest.is_empty() {
                return Err("파일을 주어야 함".into());
            }
            for f in &a.rest {
                info(Path::new(f), &a.langs)?;
            }
        }
        "install" => {
            if a.rest.is_empty() {
                return Err("파일을 주어야 함".into());
            }
            let prefix = prefix_of(&a)?;
            let opts = Options { prefix: prefix.clone(), languages: a.langs.clone(), force: a.force };
            let mut reg = RegFile::default();
            let mut done = Vec::new();
            for f in &a.rest {
                for i in install::install(Path::new(f), &opts, &mut reg)? {
                    println!("{} {}", if i.existed { "있음" } else { "설치" }, i.manifest.id.full_name());
                    done.push(i.manifest);
                }
            }
            write_reg(&a, &prefix, &reg)?;
            let all = install::installed(&prefix)?;
            for m in &done {
                for d in install::missing_dependencies(m, &all) {
                    println!("의존 패키지 없음: {} >= {} (필요: {})", d.family_name(), d.min_version, m.id.name);
                }
            }
        }
        "list" => {
            let prefix = prefix_of(&a)?;
            let all = install::installed(&prefix)?;
            for m in &all {
                print_manifest(m, "");
                for d in install::missing_dependencies(m, &all) {
                    println!("  !! 의존 패키지 없음: {} >= {}", d.family_name(), d.min_version);
                }
            }
        }
        "remove" => {
            if a.rest.is_empty() {
                return Err("full name 을 주어야 함".into());
            }
            let prefix = prefix_of(&a)?;
            let mut reg = RegFile::default();
            for full in &a.rest {
                install::remove(&prefix, full, &mut reg)?;
                println!("삭제 {full}");
            }
            write_reg(&a, &prefix, &reg)?;
        }
        "run" | "env" => {
            let target = a.rest.first().ok_or("실행할 앱을 주어야 함 (이름, family, full name, 또는 <family>!<AppId>)")?;
            let prefix = prefix_of(&a)?;
            let all = install::installed(&prefix)?;
            let launch = graph::resolve(&all, target)?;
            let exe = launch.executable()?;
            let env = launch.env(std::env::var("WINEPATH").ok().as_deref());
            if cmd == "env" {
                for (k, v) in &env {
                    println!("export {k}='{v}'");
                }
                println!("# {exe}");
                return Ok(());
            }
            let wine = std::env::var("WIKU_WINE").unwrap_or_else(|_| "wine".into());
            let dir = install::windows_apps(&prefix).join(launch.main.id.full_name());
            use std::os::unix::process::CommandExt;
            let err = std::process::Command::new(&wine)
                .arg(&exe)
                .args(&a.rest[1..])
                .current_dir(&dir)
                .env("WINEPREFIX", &prefix)
                .envs(env)
                .exec();
            return Err(format!("{wine} 실행 실패: {err}").into());
        }
        "pri" => {
            let file = a.rest.first().ok_or("resources.pri 파일을 주어야 함")?;
            let parsed = pri::parse(&std::fs::read(file)?)?;
            // 뒤의 파일들은 이 PRI 의 스키마를 쓰는 리소스 패키지 PRI (언어·배율)
            let packs = a.rest[1..]
                .iter()
                .map(|f| Ok(pri::parse(&std::fs::read(f)?)?))
                .collect::<Result<Vec<_>>>()?;
            if packs.is_empty() {
                print!("{}", pri::dump(&parsed));
            }
            print!("{}", pri::summary(&parsed, &packs));
        }
        "publisher-id" => {
            let publisher = a.rest.first().ok_or("Publisher 문자열을 주어야 함")?;
            println!("{}", identity::publisher_id(publisher));
        }
        _ => {
            eprintln!("사용법: wm-appx info|install|list|remove|run|env|publisher-id ... (자세한 것은 src/bin/wm-appx.rs 첫 주석)");
            return Err(format!("모르는 명령: {cmd}").into());
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wm-appx: {e}");
            ExitCode::FAILURE
        }
    }
}
