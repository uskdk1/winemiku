# WebView2 SDK IDL

`WebView2.idl` 과 `LICENSE.txt` 는 NuGet 패키지 `Microsoft.Web.WebView2` 1.0.4370.26 에서 그대로 가져왔다
(BSD-3-Clause, Copyright (C) Microsoft Corporation). 고치지 않는다.
`crates/wv-idl` 이 이 파일을 읽어 COM 인터페이스 정의(IID, vtable 슬롯, 함수 타입)를 Rust 로 생성한다.

갱신: https://www.nuget.org/api/v2/package/Microsoft.Web.WebView2/<버전> 의 압축을 풀어 두 파일을 바꾸고
위 버전을 고친다.
