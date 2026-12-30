//! Coordinate systems from WKT, `EPSG:nnnn` texts and GeoTIFF keys.

/// What the viewer needs to know about a cloud's coordinate system.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Crs {
    pub name: Option<String>,
    /// EPSG code of the horizontal system (never the one of a height system, a unit or a datum).
    pub epsg: Option<String>,
    pub unit: LengthUnit,
}

/// Unit of the horizontal coordinates.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum LengthUnit {
    #[default]
    Metre,
    Foot,
    UsFoot,
    /// Longitude and latitude: distances can't be measured in it.
    Degree,
}

impl LengthUnit {
    /// How many of them are as long as a metre. Heights over degrees are taken for metres.
    pub fn per_metre(self) -> f64 {
        match self {
            LengthUnit::Foot | LengthUnit::UsFoot => 3.28084,
            _ => 1.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LengthUnit::Metre => "m",
            LengthUnit::Foot => "ft",
            LengthUnit::UsFoot => "US ft",
            LengthUnit::Degree => "°",
        }
    }

    fn from_name(name: &str, factor: Option<f64>) -> Option<Self> {
        let n = name.to_ascii_lowercase();
        if n.contains("degree") {
            return Some(LengthUnit::Degree);
        }
        if let Some(f) = factor {
            if (f - 1.0).abs() < 1e-9 {
                return Some(LengthUnit::Metre);
            }
            if (f - 0.3048).abs() < 1e-9 {
                return Some(LengthUnit::Foot);
            }
            if (f - 0.304_800_609_6).abs() < 1e-8 {
                return Some(LengthUnit::UsFoot);
            }
        }
        if n.contains("metre") || n.contains("meter") {
            Some(LengthUnit::Metre)
        } else if n.contains("foot_us") || n.contains("us survey") {
            Some(LengthUnit::UsFoot)
        } else if n.contains("foot") || n.contains("feet") {
            Some(LengthUnit::Foot)
        } else {
            None
        }
    }
}

impl Crs {
    /// Surely another system. Two names alone say little, because every program spells them its own way.
    pub fn differs_from(&self, o: &Crs) -> bool {
        let known = !self.is_empty() && !o.is_empty();
        known && (self.unit != o.unit || matches!((&self.epsg, &o.epsg), (Some(a), Some(b)) if a != b))
    }

    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.epsg.is_none()
    }

    pub fn label(&self) -> String {
        match (&self.name, &self.epsg) {
            (Some(n), Some(e)) => format!("{n} (EPSG:{e})"),
            (Some(n), None) => n.clone(),
            (None, Some(e)) => format!("EPSG:{e}"),
            (None, None) => String::new(),
        }
    }

    /// Fills in what the names and codes imply: files often hold only one of the two.
    fn complete(mut self) -> Self {
        if self.epsg.is_none() {
            self.epsg = self.name.as_deref().and_then(utm_code);
        }
        if self.name.is_none() {
            self.name = self.epsg.as_deref().and_then(utm_name);
        }
        self
    }

    /// From WKT (version 1 or 2) or an `EPSG:nnnn` text, as Potree stores it.
    pub fn from_text(text: &str) -> Self {
        let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        if let Some(root) = Wkt::parse(text) {
            if let Some(crs) = root.horizontal() {
                let whole = root.name();
                let own = crs.name();
                // "WGS 84 / UTM zone 40N + EGM2008 height" says more than the horizontal part alone.
                let name = if usable(whole) { whole } else { own };
                let geographic = crs.is("GEOGCS") || crs.is("GEOGCRS") || crs.is("GEODCRS") && !crs.is_cartesian();
                let unit = if geographic { LengthUnit::Degree } else { crs.unit().unwrap_or_default() };
                return Crs { name: usable(name).then(|| name.to_string()), epsg: crs.epsg(), unit }.complete();
            }
        }
        let upper = text.to_ascii_uppercase();
        if let Some(pos) = upper.find("EPSG:") {
            let code: String = upper[pos + 5..].trim_start_matches([':', ' ']).chars().take_while(char::is_ascii_digit).collect();
            if !code.is_empty() {
                let unit = if code == "4326" { LengthUnit::Degree } else { LengthUnit::Metre };
                return Crs { name: None, epsg: Some(code), unit }.complete();
            }
        }
        // PROJ texts: "+proj=utm +zone=40 +datum=WGS84"
        if upper.contains("+PROJ=UTM") && (upper.contains("WGS84") || upper.contains("WGS 84")) {
            let zone: String =
                upper.split("+ZONE=").nth(1).unwrap_or("").chars().take_while(char::is_ascii_digit).collect();
            if let Ok(z @ 1..=60) = zone.parse::<u32>() {
                let base = if upper.contains("+SOUTH") { 32700 } else { 32600 };
                return Crs { name: None, epsg: Some((base + z).to_string()), unit: LengthUnit::Metre }.complete();
            }
        }
        if upper.contains("+PROJ=LONGLAT") {
            return Crs { unit: LengthUnit::Degree, ..Default::default() };
        }
        Crs::default()
    }
}

fn usable(name: &str) -> bool {
    !name.is_empty() && !name.eq_ignore_ascii_case("unknown") && !name.eq_ignore_ascii_case("unnamed")
}

/// "WGS 84 / UTM zone 40N", "WGS_1984_UTM_Zone_40N" -> 32640. Esri's WKT has no codes at all.
fn utm_code(name: &str) -> Option<String> {
    let n: String = name.to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let rest = n.strip_prefix("WGS84UTMZONE").or_else(|| n.strip_prefix("WGS1984UTMZONE"))?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let zone: u32 = digits.parse().ok().filter(|z| (1..=60).contains(z))?;
    match rest[digits.len()..].chars().next()? {
        'N' => Some((32600 + zone).to_string()),
        'S' => Some((32700 + zone).to_string()),
        _ => None,
    }
}

fn utm_name(code: &str) -> Option<String> {
    match code.parse::<u32>().ok()? {
        4326 => Some("WGS 84".into()),
        c @ 32601..=32660 => Some(format!("WGS 84 / UTM zone {}N", c - 32600)),
        c @ 32701..=32760 => Some(format!("WGS 84 / UTM zone {}S", c - 32700)),
        _ => None,
    }
}

/// A WKT element: `KEYWORD["text", 1.0, CHILD[...]]`.
#[derive(Debug, Default)]
struct Wkt<'a> {
    keyword: &'a str,
    values: Vec<&'a str>,
    children: Vec<Wkt<'a>>,
}

impl<'a> Wkt<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let mut pos = 0;
        let node = Self::element(text, &mut pos, 0)?;
        (!node.keyword.is_empty()).then_some(node)
    }

    fn element(t: &'a str, pos: &mut usize, depth: usize) -> Option<Self> {
        if depth > 40 {
            return None;
        }
        let bytes = t.as_bytes();
        let skip = |pos: &mut usize| {
            while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
        };
        skip(pos);
        let start = *pos;
        while *pos < bytes.len() && (bytes[*pos].is_ascii_alphanumeric() || bytes[*pos] == b'_') {
            *pos += 1;
        }
        let mut node = Wkt { keyword: &t[start..*pos], ..Default::default() };
        skip(pos);
        if *pos >= bytes.len() || !matches!(bytes[*pos], b'[' | b'(') {
            return None;
        }
        *pos += 1;
        loop {
            skip(pos);
            match bytes.get(*pos)? {
                b']' | b')' => {
                    *pos += 1;
                    return Some(node);
                }
                b',' => *pos += 1,
                b'"' => {
                    let from = *pos + 1;
                    let len = t.get(from..)?.find('"')?;
                    node.values.push(&t[from..from + len]);
                    *pos = from + len + 1;
                }
                _ => {
                    let from = *pos;
                    while *pos < bytes.len() && !matches!(bytes[*pos], b',' | b'[' | b']' | b'(' | b')') {
                        *pos += 1;
                    }
                    if matches!(bytes.get(*pos), Some(b'[' | b'(')) {
                        *pos = from;
                        node.children.push(Self::element(t, pos, depth + 1)?);
                    } else {
                        node.values.push(t.get(from..*pos)?.trim());
                    }
                }
            }
        }
    }

    fn is(&self, keyword: &str) -> bool {
        self.keyword.eq_ignore_ascii_case(keyword)
    }

    fn name(&self) -> &'a str {
        self.values.first().copied().unwrap_or("").trim()
    }

    /// The horizontal system: itself, or inside a compound or bound one.
    fn horizontal(&self) -> Option<&Wkt<'a>> {
        const HORIZONTAL: [&str; 9] =
            ["PROJCS", "PROJCRS", "PROJECTEDCRS", "GEOGCS", "GEOGCRS", "GEOGRAPHICCRS", "GEODCRS", "GEOCCS", "ENGCRS"];
        if HORIZONTAL.iter().any(|k| self.is(k)) || self.is("LOCAL_CS") {
            return Some(self);
        }
        const WRAPPERS: [&str; 5] = ["COMPD_CS", "COMPOUNDCRS", "BOUNDCRS", "SOURCECRS", "DERIVEDPROJCRS"];
        if WRAPPERS.iter().any(|k| self.is(k)) {
            return self.children.iter().find_map(|c| c.horizontal());
        }
        None
    }

    /// The element's own code. Codes of its datum, units or axes don't count.
    fn epsg(&self) -> Option<String> {
        self.children.iter().filter(|c| c.is("AUTHORITY") || c.is("ID")).find_map(|c| {
            let code = c.values.get(1)?.trim();
            (c.name().eq_ignore_ascii_case("EPSG") && !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()))
                .then(|| code.to_string())
        })
    }

    fn is_cartesian(&self) -> bool {
        self.children.iter().any(|c| c.is("CS") && c.name().eq_ignore_ascii_case("Cartesian"))
    }

    fn unit(&self) -> Option<LengthUnit> {
        let own = self
            .children
            .iter()
            .chain(self.children.iter().filter(|c| c.is("AXIS")).flat_map(|c| c.children.iter()))
            .find(|c| c.is("UNIT") || c.is("LENGTHUNIT"))?;
        LengthUnit::from_name(own.name(), own.values.get(1).and_then(|f| f.trim().parse().ok()))
    }
}

/// Collects the coordinate system from a LAS file's (extended) variable length records.
#[derive(Default)]
pub struct CrsRecords {
    wkt: Option<String>,
    keys: Vec<u8>,
    ascii: Vec<u8>,
}

impl CrsRecords {
    pub fn wants(user_id: &str, record_id: u16) -> bool {
        user_id.eq_ignore_ascii_case("LASF_Projection") && matches!(record_id, 2112 | 34735 | 34737)
    }

    pub fn add(&mut self, record_id: u16, data: &[u8]) {
        match record_id {
            2112 => {
                let text = String::from_utf8_lossy(data);
                let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
                if !text.is_empty() {
                    self.wkt = Some(text.to_string());
                }
            }
            34735 => self.keys = data.to_vec(),
            34737 => self.ascii = data.to_vec(),
            _ => {}
        }
    }

    pub fn finish(self) -> Crs {
        let wkt = self.wkt.as_deref().map(Crs::from_text).unwrap_or_default();
        if wkt.name.is_some() && wkt.epsg.is_some() {
            return wkt;
        }
        let tiff = self.geotiff();
        if wkt.is_empty() {
            return tiff;
        }
        Crs { name: wkt.name.or(tiff.name), epsg: wkt.epsg.or(tiff.epsg), unit: wkt.unit }
    }

    fn geotiff(&self) -> Crs {
        let short = |i: usize| self.keys.get(i * 2..i * 2 + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let count = short(3).unwrap_or(0) as usize;
        let mut crs = Crs::default();
        let (mut projected, mut geographic, mut model) = (None, None, 0);
        for i in 0..count {
            let (Some(key), Some(tag), Some(value)) = (short(4 + i * 4), short(5 + i * 4), short(7 + i * 4)) else {
                break;
            };
            if tag != 0 {
                continue;
            }
            // 0 and 32767 mean "undefined" and "user-defined"
            let code = (1..32767).contains(&value).then(|| value.to_string());
            match key {
                1024 => model = value,
                2048 => geographic = code,
                3072 => projected = code,
                3076 => {
                    crs.unit = match value {
                        9002 => LengthUnit::Foot,
                        9003 => LengthUnit::UsFoot,
                        _ => LengthUnit::Metre,
                    }
                }
                _ => {}
            }
        }
        if model == 2 || (projected.is_none() && geographic.is_some() && model != 1) {
            crs.unit = LengthUnit::Degree;
            crs.epsg = geographic;
        } else {
            // a projected system without a code is unknown; the code of its datum would be misleading
            crs.epsg = projected;
        }
        let text = String::from_utf8_lossy(&self.ascii);
        crs.name = text.split(['|', '\0']).map(str::trim).find(|s| usable(s)).map(str::to_string);
        crs.complete()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTM40: &str = r#"PROJCS["WGS 84 / UTM zone 40N",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563,AUTHORITY["EPSG","7030"]],AUTHORITY["EPSG","6326"]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433,AUTHORITY["EPSG","9122"]],AUTHORITY["EPSG","4326"]],PROJECTION["Transverse_Mercator"],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AXIS["Easting",EAST],AXIS["Northing",NORTH],AUTHORITY["EPSG","32640"]]"#;

    #[test]
    fn different_systems_are_noticed() {
        let crs = |name: &str, epsg: &str, unit| {
            let some = |t: &str| (!t.is_empty()).then(|| t.to_string());
            Crs { name: some(name), epsg: some(epsg), unit }
        };
        let utm = crs("WGS 84 / UTM zone 40N", "32640", LengthUnit::Metre);
        assert!(utm.differs_from(&crs("WGS 84 / UTM zone 39N", "32639", LengthUnit::Metre)));
        assert!(utm.differs_from(&crs("NAD_1983_HARN_Lambert", "", LengthUnit::Foot)));
        // the same one in another spelling, or not given at all
        assert!(!utm.differs_from(&crs("WGS_1984_UTM_Zone_40N", "", LengthUnit::Metre)));
        assert!(!utm.differs_from(&Crs::default()) && !utm.differs_from(&utm));
    }

    #[test]
    fn reads_wkt_and_plain_codes() {
        let c = Crs::from_text(UTM40);
        assert_eq!(c.label(), "WGS 84 / UTM zone 40N (EPSG:32640)");
        assert_eq!(c.unit, LengthUnit::Metre);
        assert_eq!(Crs::from_text("EPSG:32639").epsg.as_deref(), Some("32639"));
        assert_eq!(Crs::from_text("EPSG:32640").name.as_deref(), Some("WGS 84 / UTM zone 40N"));
        assert_eq!(Crs::from_text("+proj=utm +zone=40 +datum=WGS84 +units=m").epsg.as_deref(), Some("32640"));
        assert!(Crs::from_text("").is_empty());
        assert!(Crs::from_text("PROJCS[\"broken").is_empty());
    }

    /// The last code in the text belongs to the height system: this gave EPSG:3855 for the whole cloud.
    #[test]
    fn a_height_system_does_not_replace_the_horizontal_code() {
        let wkt = format!(
            r#"COMPD_CS["WGS 84 / UTM zone 40N + EGM2008 height",{UTM40},VERT_CS["EGM2008 height",VERT_DATUM["EGM2008 geoid",2005,AUTHORITY["EPSG","1027"]],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AUTHORITY["EPSG","3855"]]]"#
        );
        let c = Crs::from_text(&wkt);
        assert_eq!(c.epsg.as_deref(), Some("32640"));
        assert_eq!(c.name.as_deref(), Some("WGS 84 / UTM zone 40N + EGM2008 height"));
    }

    #[test]
    fn unit_and_datum_codes_are_not_taken() {
        let esri = r#"PROJCS["NAD_1983_HARN_Lambert_Conformal_Conic",GEOGCS["GCS",DATUM["D",SPHEROID["S",6378137,298.257]],PRIMEM["Greenwich",0],UNIT["Degree",0.017]],PROJECTION["Lambert_Conformal_Conic_2SP"],UNIT["foot",0.3048,AUTHORITY["EPSG","9002"]]]"#;
        let c = Crs::from_text(esri);
        assert_eq!((c.epsg, c.unit), (None, LengthUnit::Foot));
        let utm = r#"PROJCS["WGS_1984_UTM_Zone_40N",GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],UNIT["Meter",1.0]]"#;
        assert_eq!(Crs::from_text(utm).epsg.as_deref(), Some("32640"));
    }

    #[test]
    fn reads_wkt2() {
        let wkt = r#"COMPOUNDCRS["WGS 84 / UTM zone 40N + EGM96 height",PROJCRS["WGS 84 / UTM zone 40N",BASEGEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563,LENGTHUNIT["metre",1]]],ID["EPSG",4326]],CONVERSION["UTM zone 40N",METHOD["Transverse Mercator",ID["EPSG",9807]],ID["EPSG",16040]],CS[Cartesian,2],AXIS["(E)",east,ORDER[1],LENGTHUNIT["metre",1]],AXIS["(N)",north,ORDER[2],LENGTHUNIT["metre",1]],ID["EPSG",32640]],VERTCRS["EGM96 height",VDATUM["EGM96 geoid"],CS[vertical,1],AXIS["H",up,LENGTHUNIT["metre",1]],ID["EPSG",5773]]]"#;
        let c = Crs::from_text(wkt);
        assert_eq!((c.epsg.as_deref(), c.unit), (Some("32640"), LengthUnit::Metre));
        let geo = r#"GEOGCRS["WGS 84",DATUM["World Geodetic System 1984",ELLIPSOID["WGS 84",6378137,298.257223563]],CS[ellipsoidal,2],AXIS["lat",north],AXIS["lon",east],ANGLEUNIT["degree",0.0174532925199433],ID["EPSG",4326]]"#;
        assert_eq!(Crs::from_text(geo).unit, LengthUnit::Degree);
    }

    #[test]
    fn reads_geotiff_keys() {
        let keys = |v: &[u16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let mut r = CrsRecords::default();
        r.add(34735, &keys(&[1, 1, 0, 3, 1024, 0, 1, 1, 3072, 0, 1, 32640, 3076, 0, 1, 9001]));
        assert_eq!(r.finish().label(), "WGS 84 / UTM zone 40N (EPSG:32640)");
        // projected, but user-defined, on a known datum: the datum's code would place the cloud in degrees
        let mut r = CrsRecords::default();
        r.add(34735, &keys(&[1, 1, 0, 3, 1024, 0, 1, 1, 3072, 0, 1, 32767, 2048, 0, 1, 4326]));
        assert_eq!(r.finish().epsg, None);
        let mut r = CrsRecords::default();
        r.add(34735, &keys(&[1, 1, 0, 2, 1024, 0, 1, 2, 2048, 0, 1, 4326]));
        assert_eq!(r.finish().unit, LengthUnit::Degree);
    }
}
