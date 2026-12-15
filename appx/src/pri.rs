//! PRI(Package Resource Index, `resources.pri`) 읽기.
//!
//! 공식 문서가 없는 형식이라 chausner/PriTools (Apache-2.0) 의 형식 문서
//! "Package Resource Index File Format.md" 와 C# 구현 `PriFormat` 을 보며 옮겼다.
//! 문서와 구현이 다른 곳(풋터 매직의 바이트 순서, 확장 표의 필드 크기)은 구현을 따랐다.
//!
//! 읽은 결과는 리소스 맵마다 "아이템 경로 → 후보들(한정자 + 값)" 이다. 리소스 패키지(언어·배율)의
//! PRI 는 아이템 이름 없이 본 패키지 스키마의 아이템 번호만 갖고 있어서(`schema_ref`), 본 패키지 PRI 와
//! 합쳐야 경로를 안다.

use std::fmt;

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error(msg.into()))
}

/// 바이트 읽기. 위치는 파일 처음 기준.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    end: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], pos: usize, end: usize) -> Reader<'a> {
        Reader { data, pos, end: end.min(data.len()) }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.pos.checked_add(n).is_none_or(|e| e > self.end) {
            return err(format!("데이터가 짧음 (위치 {:#x}, {n} 바이트)", self.pos));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    /// 미리 잡을 개수: 망가진 개수 필드로 큰 할당을 하지 않게 남은 바이트로 담을 수 있는 만큼만
    fn cap(&self, n: usize, each: usize) -> usize {
        n.min((self.end - self.pos) / each)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn expect_u16(&mut self, v: u16, what: &str) -> Result<()> {
        let got = self.u16()?;
        if got != v {
            return err(format!("{what}: {v:#x} 이어야 하는데 {got:#x}"));
        }
        Ok(())
    }

    fn expect_u32(&mut self, v: u32, what: &str) -> Result<()> {
        let got = self.u32()?;
        if got != v {
            return err(format!("{what}: {v:#x} 이어야 하는데 {got:#x}"));
        }
        Ok(())
    }

    /// UTF-16 고정 길이(문자 수), 첫 NUL 에서 자른다
    fn utf16_fixed(&mut self, chars: usize) -> Result<String> {
        Ok(utf16_until_nul(self.take(chars * 2)?))
    }
}

fn utf16_until_nul(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn align8(n: usize) -> usize {
    (n + 7) & !7
}

/// 한정자 종류 (PRI 의 qualifier type 번호 그대로)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QualifierKind(pub u16);

impl QualifierKind {
    pub const LANGUAGE: QualifierKind = QualifierKind(0);
    pub const CONTRAST: QualifierKind = QualifierKind(1);
    pub const SCALE: QualifierKind = QualifierKind(2);
    pub const HOME_REGION: QualifierKind = QualifierKind(3);
    pub const TARGET_SIZE: QualifierKind = QualifierKind(4);
    pub const LAYOUT_DIRECTION: QualifierKind = QualifierKind(5);
    pub const THEME: QualifierKind = QualifierKind(6);
    pub const ALTERNATE_FORM: QualifierKind = QualifierKind(7);
    pub const DX_FEATURE_LEVEL: QualifierKind = QualifierKind(8);
    pub const CONFIGURATION: QualifierKind = QualifierKind(9);
    pub const DEVICE_FAMILY: QualifierKind = QualifierKind(10);
    pub const CUSTOM: QualifierKind = QualifierKind(11);

    pub fn name(self) -> &'static str {
        const NAMES: [&str; 12] = [
            "Language",
            "Contrast",
            "Scale",
            "HomeRegion",
            "TargetSize",
            "LayoutDirection",
            "Theme",
            "AlternateForm",
            "DXFeatureLevel",
            "Configuration",
            "DeviceFamily",
            "Custom",
        ];
        NAMES.get(self.0 as usize).copied().unwrap_or("Unknown")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Qualifier {
    pub kind: QualifierKind,
    pub value: String,
    pub priority: u16,
    /// 0..=1000
    pub fallback_score: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    String(String),
    /// 패키지 안 파일 경로 (`Assets\Logo.png`)
    Path(String),
    Data(Vec<u8>),
    /// 다른 PRI 파일에 있는 값 (아직 따라가지 않는다)
    External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub qualifiers: Vec<Qualifier>,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// 스키마의 아이템 번호 (index property)
    pub index: u32,
    pub candidates: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schema {
    pub unique_name: String,
    pub name: String,
    pub major: u16,
    pub minor: u16,
    /// 파일에 저장된 체크섬 (리소스 패키지의 스키마 참조와 같은 값)
    pub checksum: u32,
    /// 아이템 번호 → 전체 이름 (PriTools 의 FullName 과 같은 `\` 구분, 루트 이름이 앞에 온다)
    pub item_names: Vec<String>,
    /// 체크섬 계산 순서 (파일에 나온 순서)의 스코프·아이템 전체 이름
    scope_names_in_file_order: Vec<String>,
    item_names_in_file_order: Vec<String>,
}

impl Schema {
    /// 이름들로 체크섬을 다시 계산한다 (PriTools `ComputeHierarchicalSchemaVersionInfoChecksum`).
    /// 저장된 값과 같으면 스키마 이름을 제대로 읽었다는 뜻이다.
    pub fn computed_checksum(&self) -> u32 {
        fn string(h: &mut crc32fast::Hasher, s: &str) {
            let lower: String = s.chars().map(|c| c.to_ascii_lowercase()).collect();
            let mut bytes: Vec<u8> = lower.encode_utf16().flat_map(u16::to_le_bytes).collect();
            bytes.extend([0, 0]);
            h.update(&(bytes.len() as u32).to_le_bytes());
            h.update(&bytes);
        }
        fn path(s: &str) -> String {
            s.replace('\\', "/").trim_start_matches('/').to_string()
        }
        let mut h = crc32fast::Hasher::new();
        string(&mut h, &self.unique_name);
        string(&mut h, &self.name);
        h.update(&self.major.to_le_bytes());
        h.update(&self.minor.to_le_bytes());
        let marker = [0u8, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
        h.update(&marker);
        h.update(&(self.scope_names_in_file_order.len() as u32).to_le_bytes());
        for s in &self.scope_names_in_file_order {
            string(&mut h, &path(s));
        }
        h.update(&marker);
        h.update(&(self.item_names_in_file_order.len() as u32).to_le_bytes());
        for s in &self.item_names_in_file_order {
            string(&mut h, &path(s));
        }
        h.finalize()
    }

    /// MRT 에서 쓰는 경로: `/` 구분, 앞의 `/` 없음 (`Resources/AppName`)
    pub fn item_path(&self, index: u32) -> Option<String> {
        self.item_names.get(index as usize).map(|n| n.replace('\\', "/").trim_start_matches('/').to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaRef {
    pub unique_name: String,
    pub checksum: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceMap {
    /// 이 PRI 안에 스키마가 있으면 Some
    pub schema: Option<Schema>,
    /// 다른 PRI 의 스키마를 쓰면 그 스키마 (리소스 패키지): unique name 과 체크섬
    pub schema_ref: Option<SchemaRef>,
    /// PriTools 의 사전 순서와 같게 파일에 나온 순서
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionInfo {
    pub identifier: String,
    pub length: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pri {
    pub version: String,
    pub sections: Vec<SectionInfo>,
    pub maps: Vec<ResourceMap>,
}

struct RawSection {
    identifier: String,
    content: usize,
    content_end: usize,
}

struct Decisions {
    /// qualifier set 번호 → 한정자들
    qualifier_sets: Vec<Vec<Qualifier>>,
    /// decision 번호 → qualifier set 번호들
    decisions: Vec<Vec<u16>>,
}

struct DataItems {
    /// (파일 위치, 길이)
    items: Vec<(usize, usize)>,
}

pub fn parse(data: &[u8]) -> Result<Pri> {
    let mut r = Reader::new(data, 0, data.len());
    let magic = r.take(8)?;
    let version = String::from_utf8_lossy(magic).to_string();
    if !matches!(version.as_str(), "mrm_pri0" | "mrm_pri1" | "mrm_pri2" | "mrm_pri3" | "mrm_prif") {
        return err("PRI 파일이 아님 (헤더)");
    }
    r.expect_u16(0, "헤더")?;
    r.expect_u16(1, "헤더")?;
    let total = r.u32()? as usize;
    let toc = r.u32()? as usize;
    let section_start = r.u32()? as usize;
    let count = r.u16()? as usize;
    r.expect_u16(0xffff, "헤더")?;
    r.expect_u32(0, "헤더")?;
    if total > data.len() || total < 16 {
        return err("파일 크기가 헤더와 다름");
    }
    let mut f = Reader::new(data, total - 16, total);
    f.expect_u32(0xdefffade, "풋터")?;
    f.expect_u32(total as u32, "풋터 크기")?;
    if f.take(8)? != magic {
        return err("풋터 버전이 헤더와 다름");
    }

    let mut raw = Vec::with_capacity(count);
    let mut sections = Vec::with_capacity(count);
    let mut t = Reader::new(data, toc, total);
    for _ in 0..count {
        let id = t.take(16)?;
        let _flags = t.u16()?;
        let _section_flags = t.u16()?;
        let _qualifier = t.u32()?;
        let offset = t.u32()? as usize;
        let _length = t.u32()?;

        let start = section_start + offset;
        let mut s = Reader::new(data, start, total);
        if s.take(16)? != id {
            return err("섹션 식별자가 목차와 다름");
        }
        let _qualifier = s.u32()?;
        let _flags = s.u16()?;
        let _section_flags = s.u16()?;
        let length = s.u32()?;
        s.expect_u32(0, "섹션 머리")?;
        let len = length as usize;
        if len < 40 {
            return err("섹션이 너무 짧음");
        }
        let mut foot = Reader::new(data, start + len - 8, total);
        foot.expect_u32(0xdef5fade, "섹션 풋터")?;
        foot.expect_u32(length, "섹션 풋터 길이")?;
        let identifier = String::from_utf8_lossy(id).to_string();
        sections.push(SectionInfo { identifier: identifier.clone(), length });
        raw.push(RawSection { identifier, content: start + 32, content_end: start + len - 8 });
    }

    let decisions: Vec<Option<Decisions>> = raw
        .iter()
        .map(|s| (s.identifier == "[mrm_decn_info]\0").then(|| parse_decisions(data, s)).transpose())
        .collect::<Result<_>>()?;
    let data_items: Vec<Option<DataItems>> = raw
        .iter()
        .map(|s| (s.identifier == "[mrm_dataitem] \0").then(|| parse_data_items(data, s)).transpose())
        .collect::<Result<_>>()?;
    let schemas: Vec<Option<Schema>> = raw
        .iter()
        .map(|s| match s.identifier.as_str() {
            "[mrm_hschema]  \0" => parse_schema(data, s, false),
            "[mrm_hschemaex] " => parse_schema(data, s, true),
            _ => Ok(None),
        })
        .collect::<Result<_>>()?;

    let mut maps = Vec::new();
    for s in &raw {
        let v2 = match s.identifier.as_str() {
            "[mrm_res_map__]\0" => false,
            "[mrm_res_map2_]\0" => true,
            _ => continue,
        };
        maps.push(parse_resource_map(data, s, v2, &decisions, &data_items, &schemas)?);
    }
    Ok(Pri { version, sections, maps })
}

fn parse_decisions(data: &[u8], s: &RawSection) -> Result<Decisions> {
    let mut r = Reader::new(data, s.content, s.content_end);
    let n_distinct = r.u16()? as usize;
    let n_qualifiers = r.u16()? as usize;
    let n_sets = r.u16()? as usize;
    let n_decisions = r.u16()? as usize;
    let n_index = r.u16()? as usize;
    let _value_len = r.u16()?;

    let mut decision_infos = Vec::with_capacity(n_decisions);
    for _ in 0..n_decisions {
        decision_infos.push((r.u16()? as usize, r.u16()? as usize));
    }
    let mut set_infos = Vec::with_capacity(n_sets);
    for _ in 0..n_sets {
        set_infos.push((r.u16()? as usize, r.u16()? as usize));
    }
    let mut qualifier_infos = Vec::with_capacity(n_qualifiers);
    for _ in 0..n_qualifiers {
        let index = r.u16()? as usize;
        let priority = r.u16()?;
        let fallback = r.u16()?;
        r.expect_u16(0, "한정자")?;
        qualifier_infos.push((index, priority, fallback));
    }
    let mut distinct = Vec::with_capacity(n_distinct);
    for _ in 0..n_distinct {
        let _atom = r.u16()?;
        let kind = r.u16()?;
        let _op = r.u16()?;
        let _value_type = r.u16()?;
        let offset = r.u32()? as usize;
        distinct.push((kind, offset));
    }
    let mut index_table = Vec::with_capacity(n_index);
    for _ in 0..n_index {
        index_table.push(r.u16()? as usize);
    }
    let values_start = r.pos;

    let qualifiers: Vec<Qualifier> = qualifier_infos
        .iter()
        .map(|&(index, priority, fallback_score)| {
            let &(kind, offset) = distinct.get(index).ok_or_else(|| Error("한정자 번호가 범위 밖".into()))?;
            let start = values_start + offset * 2;
            if start > s.content_end {
                return err("한정자 값 위치가 범위 밖");
            }
            Ok(Qualifier {
                kind: QualifierKind(kind),
                value: utf16_until_nul(&data[start..s.content_end]),
                priority,
                fallback_score,
            })
        })
        .collect::<Result<_>>()?;

    let lookup = |i: usize| index_table.get(i).copied().ok_or_else(|| Error("색인 표 범위 밖".into()));
    let qualifier_sets = set_infos
        .iter()
        .map(|&(first, n)| {
            (0..n)
                .map(|j| {
                    let q = lookup(first + j)?;
                    qualifiers.get(q).cloned().ok_or_else(|| Error("한정자 번호가 범위 밖".into()))
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<_>>()?;
    let decisions = decision_infos
        .iter()
        .map(|&(first, n)| (0..n).map(|j| lookup(first + j).map(|v| v as u16)).collect::<Result<Vec<_>>>())
        .collect::<Result<_>>()?;
    Ok(Decisions { qualifier_sets, decisions })
}

fn parse_data_items(data: &[u8], s: &RawSection) -> Result<DataItems> {
    let mut r = Reader::new(data, s.content, s.content_end);
    r.expect_u32(0, "데이터 아이템")?;
    let n_strings = r.u16()? as usize;
    let n_blobs = r.u16()? as usize;
    let total = r.u32()? as usize;
    let start = r.pos + n_strings * 4 + n_blobs * 8;
    if start + total > s.content_end {
        return err("데이터 아이템이 섹션 밖");
    }
    let mut items = Vec::with_capacity(n_strings + n_blobs);
    for _ in 0..n_strings {
        let off = r.u16()? as usize;
        let len = r.u16()? as usize;
        items.push((start + off, len));
    }
    for _ in 0..n_blobs {
        let off = r.u32()? as usize;
        let len = r.u32()? as usize;
        items.push((start + off, len));
    }
    if items.iter().any(|&(o, l)| o + l > start + total) {
        return err("데이터 아이템이 범위 밖");
    }
    Ok(DataItems { items })
}

fn parse_schema(data: &[u8], s: &RawSection, extended: bool) -> Result<Option<Schema>> {
    if s.content == s.content_end {
        return Ok(None);
    }
    let mut r = Reader::new(data, s.content, s.content_end);
    r.expect_u16(1, "스키마")?;
    let unique_len = r.u16()? as usize;
    let name_len = r.u16()? as usize;
    r.expect_u16(0, "스키마")?;
    let ascii_names = if extended {
        match r.take(16)? {
            b"[def_hnamesx]  \0" => true,
            b"[def_hnames]   \0" => false,
            _ => return err("스키마 hnames 식별자를 모름"),
        }
    } else {
        false
    };
    let major = r.u16()?;
    let minor = r.u16()?;
    r.expect_u32(0, "스키마 버전")?;
    let checksum = r.u32()?;
    let n_scopes = r.u32()? as usize;
    let n_items = r.u32()? as usize;
    let unique_name = r.utf16_fixed(unique_len)?;
    let name = r.utf16_fixed(name_len)?;
    r.expect_u16(0, "스키마")?;

    let _max_path = r.u16()?;
    r.expect_u16(0, "스키마 이름")?;
    r.expect_u32((n_scopes + n_items) as u32, "스키마 이름 수")?;
    r.expect_u32(n_scopes as u32, "스키마 스코프 수")?;
    r.expect_u32(n_items as u32, "스키마 아이템 수")?;
    let unicode_len = r.u32()? as usize;
    let _total = r.u32()?;
    let ascii_len = if ascii_names { r.u32()? as usize } else { 0 };

    struct Info {
        parent: usize,
        full_path_len: u16,
        flags: u8,
        name_offset: usize,
        index: usize,
    }
    let mut infos = Vec::with_capacity(r.cap(n_scopes + n_items, 12));
    for _ in 0..n_scopes + n_items {
        let parent = r.u16()? as usize;
        let full_path_len = r.u16()?;
        let _upper = r.u16()?;
        let _name_len = r.u8()?;
        let flags = r.u8()?;
        let name_offset = r.u16()? as usize | (((flags & 0xf) as usize) << 16);
        let index = r.u16()? as usize;
        infos.push(Info { parent, full_path_len, flags, name_offset, index });
    }
    let mut scope_order = Vec::with_capacity(r.cap(n_scopes, 8));
    for _ in 0..n_scopes {
        scope_order.push(r.u16()? as usize);
        r.take(6)?;
    }
    let mut item_order = Vec::with_capacity(r.cap(n_items, 2));
    for _ in 0..n_items {
        item_order.push(r.u16()? as usize);
    }
    let unicode = r.pos;
    let ascii = unicode + unicode_len * 2;
    if ascii + ascii_len > s.content_end {
        return err("스키마 이름 블록이 섹션 밖");
    }

    let mut scope_names = vec![None; n_scopes];
    let mut item_names = vec![None; n_items];
    let mut names = Vec::with_capacity(infos.len());
    for info in &infos {
        let name = if info.full_path_len == 0 {
            String::new()
        } else if info.flags & 0x20 != 0 {
            let start = ascii + info.name_offset;
            let end = ascii + ascii_len;
            if start > end {
                return err("이름 위치가 범위 밖");
            }
            let bytes: Vec<u8> = data[start..end].iter().copied().take_while(|&b| b != 0).collect();
            String::from_utf8_lossy(&bytes).to_string()
        } else {
            let start = unicode + info.name_offset * 2;
            if start > ascii {
                return err("이름 위치가 범위 밖");
            }
            utf16_until_nul(&data[start..ascii])
        };
        names.push(name);
    }

    // 전체 이름: 부모 스코프의 전체 이름 + "\" + 이름 (스코프는 부모가 먼저 나온다고 보지 않고 재귀로)
    fn full_name(i: usize, infos: &[Info], names: &[String], depth: usize) -> Result<String> {
        let info = &infos[i];
        let parent_info = infos.get(info.parent).ok_or_else(|| Error("부모 번호가 범위 밖".into()))?;
        let is_scope = info.flags & 0x10 != 0;
        if depth > 256 || (is_scope && parent_info.index == info.index) {
            return Ok(names[i].clone());
        }
        Ok(format!("{}\\{}", full_name(info.parent, infos, names, depth + 1)?, names[i]))
    }
    for (i, info) in infos.iter().enumerate() {
        let name = full_name(i, &infos, &names, 0)?;
        let slot = if info.flags & 0x10 != 0 { scope_names.get_mut(info.index) } else { item_names.get_mut(info.index) };
        match slot {
            Some(s @ None) => *s = Some(name),
            _ => return err("스키마 번호가 겹치거나 범위 밖"),
        }
    }
    let scope_names: Vec<String> = scope_names.into_iter().map(|n| n.unwrap_or_default()).collect();
    let item_names: Vec<String> = item_names.into_iter().map(|n| n.unwrap_or_default()).collect();
    let in_order = |order: &[usize], names: &[String]| -> Result<Vec<String>> {
        order
            .iter()
            .map(|&i| {
                let index = infos.get(i).ok_or_else(|| Error("스키마 순서 표가 범위 밖".into()))?.index;
                names.get(index).cloned().ok_or_else(|| Error("스키마 순서 표가 범위 밖".into()))
            })
            .collect()
    };
    let scope_names_in_file_order = in_order(&scope_order, &scope_names)?;
    let item_names_in_file_order = in_order(&item_order, &item_names)?;
    Ok(Some(Schema {
        unique_name,
        name,
        major,
        minor,
        checksum,
        item_names,
        scope_names_in_file_order,
        item_names_in_file_order,
    }))
}

fn parse_resource_map(
    data: &[u8],
    s: &RawSection,
    v2: bool,
    decisions: &[Option<Decisions>],
    data_items: &[Option<DataItems>],
    schemas: &[Option<Schema>],
) -> Result<ResourceMap> {
    let mut r = Reader::new(data, s.content, s.content_end);
    let env_len = r.u16()? as usize;
    let n_env = r.u16()?;
    if v2 != (env_len == 0 && n_env == 0) {
        return err("리소스 맵 환경 참조가 버전과 맞지 않음");
    }
    let schema_section = r.u16()? as usize;
    let schema_ref_len = r.u16()? as usize;
    let decision_section = r.u16()? as usize;
    let n_value_types = r.u16()? as usize;
    let n_item_groups = r.u16()? as usize;
    let n_groups = r.u16()? as usize;
    let n_item_infos = r.u32()? as usize;
    let n_candidates = r.u32()? as usize;
    let data_len = r.u32()? as usize;
    let large_len = r.u32()? as usize;

    let dec = decisions
        .get(decision_section)
        .and_then(Option::as_ref)
        .ok_or_else(|| Error("리소스 맵의 decision 섹션이 없음".into()))?;
    r.take(env_len)?;

    let schema_ref = if schema_ref_len != 0 {
        let mut h = Reader::new(data, r.pos, r.pos + schema_ref_len);
        r.take(schema_ref_len)?;
        let _major = h.u16()?;
        let _minor = h.u16()?;
        h.expect_u32(0, "스키마 참조")?;
        let checksum = h.u32()?;
        h.take(8)?;
        let len = h.u16()? as usize;
        h.expect_u16(0, "스키마 참조")?;
        h.expect_u32(7, "스키마 참조")?;
        h.expect_u32(7, "스키마 참조")?;
        Some(SchemaRef { unique_name: h.utf16_fixed(len)?, checksum })
    } else {
        None
    };

    let mut value_types = Vec::with_capacity(n_value_types);
    for _ in 0..n_value_types {
        r.expect_u32(4, "값 종류 표")?;
        value_types.push(r.u32()?);
    }
    let mut item_groups = Vec::with_capacity(n_item_groups);
    for _ in 0..n_item_groups {
        item_groups.push((r.u16()? as usize, r.u16()? as usize));
    }
    let mut groups = Vec::with_capacity(n_groups);
    for _ in 0..n_groups {
        groups.push((r.u16()? as usize, r.u16()? as usize));
    }
    let mut item_infos = Vec::with_capacity(r.cap(n_item_infos, 4));
    for _ in 0..n_item_infos {
        item_infos.push((r.u16()? as usize, r.u16()? as usize));
    }
    if large_len != 0 {
        let mut l = Reader::new(data, r.pos, r.pos + large_len);
        r.take(large_len)?;
        let a = l.u32()?;
        let b = l.u32()?;
        let c = l.u32()?;
        for _ in 0..a {
            item_groups.push((l.u32()? as usize, l.u32()? as usize));
        }
        for _ in 0..b {
            groups.push((l.u32()? as usize, l.u32()? as usize));
        }
        for _ in 0..c {
            item_infos.push((l.u32()? as usize, l.u32()? as usize));
        }
        if l.pos != l.end {
            return err("확장 표 길이가 맞지 않음");
        }
    }

    enum Raw {
        Item { value_type: u32, source_file: u16, index: usize, section: usize },
        Embedded { value_type: u32, len: usize, offset: usize },
    }
    let value_type = |i: u8| value_types.get(i as usize).copied().ok_or_else(|| Error("값 종류 번호가 범위 밖".into()));
    let mut raw = Vec::with_capacity(r.cap(n_candidates, 8));
    for _ in 0..n_candidates {
        match r.u8()? {
            1 => {
                let value_type = value_type(r.u8()?)?;
                let source_file = r.u16()?;
                let index = r.u16()? as usize;
                let section = r.u16()? as usize;
                raw.push(Raw::Item { value_type, source_file, index, section });
            }
            0 => {
                let value_type = value_type(r.u8()?)?;
                let len = r.u16()? as usize;
                let offset = r.u32()? as usize;
                raw.push(Raw::Embedded { value_type, len, offset });
            }
            t => return err(format!("후보 종류를 모름: {t}")),
        }
    }
    let embedded = r.pos;
    if embedded + data_len > s.content_end {
        return err("내장 데이터가 섹션 밖");
    }
    if align8(embedded + data_len - s.content) != s.content_end - s.content {
        return err("리소스 맵 섹션 길이가 맞지 않음");
    }

    let decode = |value_type: u32, bytes: &[u8]| -> Value {
        let text8 = || String::from_utf8_lossy(bytes).trim_end_matches('\0').to_string();
        match value_type {
            0 => Value::String(utf16_until_nul(bytes)),
            1 => Value::Path(utf16_until_nul(bytes)),
            3 | 4 => Value::String(text8()),
            5 | 6 => Value::Path(text8()),
            _ => Value::Data(bytes.to_vec()),
        }
    };

    let mut items = Vec::new();
    for &(first_item, group) in &item_groups {
        let (size, first_info) = match groups.get(group) {
            Some(&g) => g,
            None => (1, group - groups.len()),
        };
        for k in 0..size {
            let &(decision, first_candidate) =
                item_infos.get(first_info + k).ok_or_else(|| Error("iteminfo 번호가 범위 밖".into()))?;
            let sets = dec.decisions.get(decision).ok_or_else(|| Error("decision 번호가 범위 밖".into()))?;
            let mut candidates = Vec::with_capacity(sets.len());
            for (j, &set) in sets.iter().enumerate() {
                let qualifiers =
                    dec.qualifier_sets.get(set as usize).cloned().ok_or_else(|| Error("한정자 묶음 번호가 범위 밖".into()))?;
                let value = match raw.get(first_candidate + j).ok_or_else(|| Error("후보 번호가 범위 밖".into()))? {
                    Raw::Item { source_file, .. } if *source_file != 0 => Value::External,
                    &Raw::Item { value_type, index, section, .. } => {
                        let items = data_items
                            .get(section)
                            .and_then(Option::as_ref)
                            .ok_or_else(|| Error("데이터 아이템 섹션이 없음".into()))?;
                        let &(o, l) = items.items.get(index).ok_or_else(|| Error("데이터 아이템 번호가 범위 밖".into()))?;
                        decode(value_type, &data[o..o + l])
                    }
                    &Raw::Embedded { value_type, len, offset } => {
                        if offset + len > data_len {
                            return err("내장 데이터 위치가 범위 밖");
                        }
                        decode(value_type, &data[embedded + offset..embedded + offset + len])
                    }
                };
                candidates.push(Candidate { qualifiers, value });
            }
            items.push(Item { index: (first_item + k) as u32, candidates });
        }
    }

    let schema = schemas.get(schema_section).cloned().flatten();
    Ok(ResourceMap { schema, schema_ref, items })
}

/// PriTools PriInfo 와 같은 형식으로 출력 (대조 시험용)
pub fn dump(pri: &Pri) -> String {
    let mut out = String::from("Sections:\n");
    for s in &pri.sections {
        let id = s.identifier.trim_end_matches(['\0', ' ']);
        out += &format!("  {id} length: {}\n", s.length);
    }
    out += "\nCandidates:\n";
    for map in &pri.maps {
        if map.schema_ref.is_some() {
            continue;
        }
        for item in &map.items {
            let name = map.schema.as_ref().and_then(|s| s.item_names.get(item.index as usize)).cloned().unwrap_or_default();
            out += &format!("  {name}:\n");
            for c in &item.candidates {
                let q: Vec<String> = c.qualifiers.iter().map(|q| format!("{}={}", q.kind.name(), q.value)).collect();
                let v = match &c.value {
                    Value::String(s) | Value::Path(s) => s.clone(),
                    Value::Data(d) => format!("<{} bytes>", d.len()),
                    Value::External => "<external>".into(),
                };
                out += &format!("    Candidate {}: {}\n", q.join(", "), v);
            }
        }
    }
    out
}

/// 스키마·체크섬 요약. `others` 는 이 PRI 의 스키마를 참조하는 리소스 패키지 PRI 들
pub fn summary(pri: &Pri, others: &[Pri]) -> String {
    let mut out = String::new();
    for map in &pri.maps {
        if let Some(s) = &map.schema {
            let computed = s.computed_checksum();
            out += &format!(
                "# 맵 {} (unique {}), 아이템 {}, 체크섬 {:#010x} 계산 {:#010x} {}\n",
                s.name,
                s.unique_name,
                s.item_names.len(),
                s.checksum,
                computed,
                if computed == s.checksum { "맞음" } else { "틀림" }
            );
        }
    }
    for other in others {
        for map in &other.maps {
            let Some(r) = &map.schema_ref else { continue };
            let schema = pri.maps.iter().filter_map(|m| m.schema.as_ref()).find(|s| s.unique_name == r.unique_name);
            match schema {
                Some(s) => {
                    out += &format!(
                        "# 리소스 팩 → {} 체크섬 {}\n",
                        s.unique_name,
                        if s.checksum == r.checksum { "맞음" } else { "틀림" }
                    );
                    for item in &map.items {
                        out += &format!("  {}:\n", s.item_path(item.index).unwrap_or_default());
                        for c in &item.candidates {
                            let q: Vec<String> =
                                c.qualifiers.iter().map(|q| format!("{}={}", q.kind.name(), q.value)).collect();
                            if let Value::String(v) | Value::Path(v) = &c.value {
                                out += &format!("    Candidate {}: {}\n", q.join(", "), v);
                            }
                        }
                    }
                }
                None => out += &format!("# 리소스 팩의 스키마 {} 를 찾지 못함\n", r.unique_name),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_garbage_without_panicking() {
        assert!(parse(b"").is_err());
        assert!(parse(b"not a pri file at all").is_err());
        let mut header = b"mrm_pri2".to_vec();
        header.extend([0, 0, 1, 0]);
        header.extend(1000u32.to_le_bytes());
        header.extend([0; 20]);
        assert!(parse(&header).is_err());
    }

    #[test]
    fn utf16_helpers() {
        let b: Vec<u8> = "가a\0zz".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(utf16_until_nul(&b), "가a");
        assert_eq!(utf16_until_nul(&b[..3]), "가");
        assert_eq!(align8(9), 16);
        assert_eq!(QualifierKind::SCALE.name(), "Scale");
        assert_eq!(QualifierKind(99).name(), "Unknown");
    }

    /// 실제 패키지로 시험: WM_APPX_TEST_APPS=<prefix>/drive_c/Program Files/WindowsApps
    /// (Windows 라이선스 파일이라 저장소에는 넣지 않는다)
    #[test]
    fn real_packages_if_present() {
        let Some(dir) = std::env::var_os("WM_APPX_TEST_APPS") else { return };
        let mut checked = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path().join("resources.pri");
            let Ok(data) = std::fs::read(&path) else { continue };
            let pri = parse(&data).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            for s in pri.maps.iter().filter_map(|m| m.schema.as_ref()) {
                assert_eq!(s.computed_checksum(), s.checksum, "{}", path.display());
            }
            // 망가진 파일도 패닉 없이 오류(또는 다른 값)여야 한다: 바이트를 군데군데 뒤집어 본다
            if data.len() <= 2 << 20 {
                let mut broken = data.clone();
                for i in (0..data.len()).step_by(data.len() / 3000 + 1) {
                    broken[i] ^= 0xff;
                    let _ = parse(&broken);
                    broken[i] = data[i];
                }
            }
            checked += 1;
        }
        assert!(checked > 0, "resources.pri 를 하나도 찾지 못함");
    }
}
