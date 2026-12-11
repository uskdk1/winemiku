//! 호스트 객체 (`AddHostObjectToScript` → `chrome.webview.hostObjects`).
//!
//! 페이지 JS 의 Proxy 가 속성 읽기·쓰기·메서드 호출을 `wm-host://call/` 로 **동기 XHR** 을 보내 기다린다.
//! 호스트는 그 요청을 ToClient::HostCall 로 DLL 에 넘기고, DLL 은 앱의 IDispatch 를 불러 HostReply 로 답한다.
//!
//! 요청(JSON):
//! - `{"op":"root","name":"bridge"}`                — AddHostObjectToScript 로 등록된 이름
//! - `{"op":"get","obj":3,"name":"information"}`    — 속성 읽기 (메서드면 메서드 표시를 돌려준다)
//! - `{"op":"set","obj":3,"name":"X","value":1}`
//! - `{"op":"call","obj":3,"name":"Hide","args":[…]}` — name 이 빈 문자열이면 기본 멤버
//!
//! 응답: `{"ok":true,"value":V}` 또는 `{"ok":false,"error":"…"}`.
//! V 는 JSON 기본값이거나 `{"$wmobj":id}`(원격 객체), `{"$wmmethod":1}`(메서드), `{"$wmundef":1}`(없음).
//! 인자 안의 원격 객체도 `{"$wmobj":id}` 로 보낸다.

use crate::json::Json;

#[derive(Debug, Clone, PartialEq)]
pub enum Req {
    Root { name: String },
    Get { obj: u64, name: String },
    Set { obj: u64, name: String, value: Json },
    Call { obj: u64, name: String, args: Vec<Json> },
}

pub fn parse_req(s: &str) -> Option<Req> {
    let j = Json::parse(s)?;
    let name = || j.get("name").and_then(|x| x.as_str()).map(str::to_string);
    let obj = || j.get("obj").and_then(|x| x.as_f64()).filter(|n| *n >= 0.0).map(|n| n as u64);
    Some(match j.get("op")?.as_str()? {
        "root" => Req::Root { name: name()? },
        "get" => Req::Get { obj: obj()?, name: name()? },
        "set" => Req::Set { obj: obj()?, name: name()?, value: j.get("value").cloned().unwrap_or(Json::Null) },
        "call" => Req::Call {
            obj: obj()?,
            name: name()?,
            args: match j.get("args") {
                Some(Json::Arr(a)) => a.clone(),
                _ => Vec::new(),
            },
        },
        _ => return None,
    })
}

/// 응답 값
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Json(Json),
    Object(u64),
    Method,
    Undefined,
}

/// 인자 안의 원격 객체 표시 `{"$wmobj":id}` 를 알아본다
pub fn as_object_ref(j: &Json) -> Option<u64> {
    match j {
        Json::Obj(v) if v.len() == 1 && v[0].0 == "$wmobj" => v[0].1.as_f64().map(|n| n as u64),
        _ => None,
    }
}

pub fn reply_ok(v: Val) -> String {
    let value = match v {
        Val::Json(j) => j,
        Val::Object(id) => Json::obj([("$wmobj", Json::Num(id as f64))]),
        Val::Method => Json::obj([("$wmmethod", Json::Num(1.0))]),
        Val::Undefined => Json::obj([("$wmundef", Json::Num(1.0))]),
    };
    Json::obj([("ok", Json::Bool(true)), ("value", value)]).to_json()
}

pub fn reply_err(msg: &str) -> String {
    Json::obj([("ok", Json::Bool(false)), ("error", Json::Str(msg.into()))]).to_json()
}

/// 페이지에 넣는 JS: chrome.webview.hostObjects (sync / 비동기). chrome.webview 폴리필 뒤에 실행
pub const JS: &str = r#"(function () {
  if (!window.chrome || !window.chrome.webview) return;
  function rpc(req) {
    const x = new XMLHttpRequest();
    x.open("POST", "wm-host://call/", false);
    x.send(JSON.stringify(req));
    const r = JSON.parse(x.responseText);
    if (!r.ok) throw new Error(r.error);
    return r.value;
  }
  function unwrap(v) {
    if ((typeof v === "object" || typeof v === "function") && v !== null && v.__wmHostId !== undefined) return { $wmobj: v.__wmHostId };
    return v;
  }
  function wrap(v, obj, name) {
    if (v && typeof v === "object") {
      if ("$wmobj" in v) return proxy(v.$wmobj);
      if ("$wmmethod" in v) return function (...args) { return wrap(rpc({ op: "call", obj, name, args: args.map(unwrap) })); };
      if ("$wmundef" in v) return undefined;
    }
    return v;
  }
  function proxy(id) {
    return new Proxy(function () {}, {
      get(t, name) {
        if (name === "__wmHostId") return id;
        if (typeof name !== "string" || name === "then" || name === "toJSON") return undefined;
        return wrap(rpc({ op: "get", obj: id, name }), id, name);
      },
      set(t, name, value) { rpc({ op: "set", obj: id, name, value: unwrap(value) }); return true; },
      apply(t, self, args) { return wrap(rpc({ op: "call", obj: id, name: "", args: args.map(unwrap) })); },
    });
  }
  const roots = {};
  const sync = new Proxy({}, {
    get(t, name) {
      if (typeof name !== "string") return undefined;
      if (!(name in roots)) {
        const v = rpc({ op: "root", name });
        if (v === null || (v && v.$wmundef)) return undefined;
        roots[name] = wrap(v);
      }
      return roots[name];
    },
  });
  // 비동기: 각 단계는 Promise 처럼 기다릴 수 있는 Proxy (실제 호출은 동기 rpc 를 미뤄서 한다)
  function later(fn) {
    return new Proxy(function () {}, {
      get(t, k) {
        if (k === "then") return (res, rej) => { try { res(fn()); } catch (e) { rej(e); } };
        if (typeof k !== "string") return undefined;
        return later(() => fn()[k]);
      },
      set(t, k, v) { fn()[k] = v; return true; },
      apply(t, self, args) { return later(() => fn()(...args)); },
    });
  }
  const asyncRoot = new Proxy({}, {
    get(t, name) {
      if (name === "sync") return sync;
      if (name === "options") return {};
      if (name === "cleanupSome") return function () {};
      if (typeof name !== "string") return undefined;
      return later(() => sync[name]);
    },
  });
  window.chrome.webview.hostObjects = asyncRoot;
})();"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests() {
        assert_eq!(parse_req(r#"{"op":"root","name":"bridge"}"#), Some(Req::Root { name: "bridge".into() }));
        assert_eq!(
            parse_req(r#"{"op":"call","obj":3,"name":"F","args":[1,{"$wmobj":7}]}"#),
            Some(Req::Call {
                obj: 3,
                name: "F".into(),
                args: vec![Json::Num(1.0), Json::obj([("$wmobj", Json::Num(7.0))])]
            })
        );
        assert_eq!(as_object_ref(&Json::obj([("$wmobj", Json::Num(7.0))])), Some(7));
        assert_eq!(parse_req(r#"{"op":"get","name":"x"}"#), None); // obj 없음
        assert_eq!(parse_req("nope"), None);
    }

    #[test]
    fn replies() {
        assert_eq!(reply_ok(Val::Object(4)), r#"{"ok":true,"value":{"$wmobj":4}}"#);
        assert_eq!(reply_ok(Val::Json(Json::Str("ko".into()))), r#"{"ok":true,"value":"ko"}"#);
        assert_eq!(reply_err("없음"), r#"{"ok":false,"error":"없음"}"#);
    }
}
