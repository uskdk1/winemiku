//! 우리가 흉내 내는 브라우저 신원 (Edge WebView2). UA 문자열, navigator.userAgentData, Sec-CH-UA 헤더가
//! 서로 어긋나면 사이트가 봇으로 보므로 (교보에서 겪음) 여기 한 곳에서만 정한다.

/// 가짜 런타임 버전 (가짜 런타임 폴더 이름과 같아야 한다)
pub const FULL_VERSION: &str = "158.0.4370.61";
pub const MAJOR: &str = "158";

/// Edge WebView2 158 의 UA (Chromium 의 축약 UA 형식)
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36 Edg/158.0.0.0";

/// 웹 확장 초기화 데이터에서 "앱이 정한 UA" 줄의 이름 (머리글로 보내지 않는다. wv-host ua.rs, wv-webext)
pub const INIT_UA_KEY: &str = "wm-ua";

/// GREASE 브랜드 (Chromium 은 버전마다 바꾼다)
const GREASE: (&str, &str) = ("Not_A Brand", "99");

/// (brand, 주 버전) — 진짜 WebView2 와 같은 구성
pub fn brands() -> [(&'static str, &'static str); 4] {
    [("Chromium", MAJOR), ("Microsoft Edge WebView2", MAJOR), ("Microsoft Edge", MAJOR), GREASE]
}

/// (brand, 전체 버전) — getHighEntropyValues 의 fullVersionList
pub fn full_brands() -> [(&'static str, &'static str); 4] {
    [
        ("Chromium", FULL_VERSION),
        ("Microsoft Edge WebView2", FULL_VERSION),
        ("Microsoft Edge", FULL_VERSION),
        (GREASE.0, "99.0.0.0"),
    ]
}

fn sf_list(b: &[(&str, &str)]) -> String {
    b.iter().map(|(n, v)| format!("\"{n}\";v=\"{v}\"")).collect::<Vec<_>>().join(", ")
}

/// 모든 https 요청에 붙이는 저엔트로피 Client Hints (이름, 값)
pub fn client_hint_headers() -> Vec<(&'static str, String)> {
    vec![
        ("Sec-CH-UA", sf_list(&brands())),
        ("Sec-CH-UA-Mobile", "?0".into()),
        ("Sec-CH-UA-Platform", "\"Windows\"".into()),
    ]
}

/// `navigator.userAgentData` 를 만드는 JS (문서 시작 때 실행)
pub fn user_agent_data_js() -> String {
    let list = |b: &[(&str, &str)]| {
        b.iter()
            .map(|(n, v)| format!("{{brand:{},version:{}}}", crate::conv::json_string(n), crate::conv::json_string(v)))
            .collect::<Vec<_>>()
            .join(",")
    };
    format!(
        r#"(function () {{
  if (navigator.userAgentData) return;
  const brands = Object.freeze([{brands}].map(Object.freeze));
  const full = [{full}];
  const high = {{
    architecture: "x86", bitness: "64", model: "", platform: "Windows", platformVersion: "15.0.0",
    uaFullVersion: {fullver}, wow64: false, formFactors: ["Desktop"], fullVersionList: full,
  }};
  class NavigatorUAData {{
    get brands() {{ return brands; }}
    get mobile() {{ return false; }}
    get platform() {{ return "Windows"; }}
    getHighEntropyValues(hints) {{
      const r = {{ brands: brands.slice(), mobile: false, platform: "Windows" }};
      for (const h of hints || []) if (h in high) r[h] = high[h];
      return Promise.resolve(r);
    }}
    toJSON() {{ return {{ brands: brands.slice(), mobile: false, platform: "Windows" }}; }}
  }}
  const data = new NavigatorUAData();
  Object.defineProperty(Navigator.prototype, "userAgentData", {{ get() {{ return data; }}, configurable: true, enumerable: true }});
}})();"#,
        brands = list(&brands()),
        full = list(&full_brands()),
        fullver = crate::conv::json_string(FULL_VERSION),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_ch_ua_format() {
        let h = client_hint_headers();
        assert_eq!(h[0].0, "Sec-CH-UA");
        assert_eq!(
            h[0].1,
            r#""Chromium";v="158", "Microsoft Edge WebView2";v="158", "Microsoft Edge";v="158", "Not_A Brand";v="99""#
        );
        assert!(USER_AGENT.contains(&format!("Chrome/{MAJOR}.")) && USER_AGENT.contains(&format!("Edg/{MAJOR}.")));
        assert!(FULL_VERSION.starts_with(MAJOR));
    }

    #[test]
    fn js_mentions_brands() {
        let js = user_agent_data_js();
        assert!(js.contains(r#"{brand:"Microsoft Edge WebView2",version:"158"}"#));
        assert!(js.contains(r#"uaFullVersion: "158.0.4370.61""#));
    }
}
