use std::io::Read;
use ox_status::{Observation, service::{Request, Operation, VERSION}};

fn main() {
    if let Err(error) = run() { eprintln!("{error}"); std::process::exit(1); }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "--help".into());
    if arg == "--help" {
        println!("jev-status --demo | --stdin\nUses OX authentication (typesafe). Sends only the supplied text to TypeSafe.");
        return Ok(());
    }
    let samples: Vec<(&str, String, bool)> = match arg.as_str() {
        "--demo" => vec![
            ("exploring", "Assistant: 로그인 실패 원인을 찾고 있습니다. 인증 처리 코드와 최근 오류 로그를 읽으며 토큰 갱신 경로를 추적 중입니다.".into(), true),
            ("editing", "Assistant: 원인을 찾았습니다. 현재 토큰 갱신 함수와 오류 처리 코드를 수정하고 있습니다.".into(), true),
            ("verifying", "Assistant: 수정한 코드를 검증 중입니다. cargo test를 실행했으며 현재 로그인 회귀 테스트가 돌아가고 있습니다.".into(), true),
            ("needs_input", "Assistant: 두 인증 방식이 모두 가능합니다. OAuth로 진행할까요, API 키 방식으로 진행할까요? 선택해 주시면 계속하겠습니다.".into(), false),
            ("needs_review", "Assistant: 변경 내용을 준비했습니다. 아래 diff를 검토해 주세요. 승인해 주시면 적용하겠습니다.".into(), false),
        ],
        "--stdin" => {
            let mut text = String::new();
            std::io::stdin().take(65_537).read_to_string(&mut text)?;
            if text.len() > 65_536 { return Err("Input exceeds 64 KiB".into()); }
            vec![("stdin", text, false)]
        }
        _ => return Err("Use --demo or --stdin".into()),
    };
    for (name, text, running) in samples {
        let response = ox_status::native::respond(Request { version: VERSION, id: 1,
            operation: Operation::Classify { observation: Observation::new(format!("demo:{name}"), 1, &text, running) } });
        let result = response.result?;
        println!("{}", serde_json::json!({"sample":name, "result":result}));
    }
    Ok(())
}
