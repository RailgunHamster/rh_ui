//! Typed provider registry. Names are resolved only at compile/link time.
use super::{Arc, BTreeMap, Deserialize, Serialize, key};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiType {
    Number,
    Bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiFunctionSchema {
    pub name: String,
    pub version: u32,
    pub params: Vec<UiType>,
    pub result: UiType,
    pub pure: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Import {
    id: u64,
    version: u32,
    pub(super) params: Vec<UiType>,
    pub(super) result: UiType,
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .enumerate()
            .all(|(i, c)| c.is_ascii_alphabetic() || c == b'_' || i > 0 && c.is_ascii_digit())
}
impl UiFunctionSchema {
    pub fn validate(&self) -> Result<(), String> {
        if !self.pure
            || self.version == 0
            || self.params.len() > 8
            || self.name.len() > 128
            || !self.name.contains('.')
            || self.name.starts_with("Vm.")
            || !self.name.split('.').all(identifier)
        {
            return Err(format!("invalid UI pure function {}", self.name));
        }
        Ok(())
    }
    pub(super) fn import(&self) -> Import {
        Import {
            id: key(&self.name),
            version: self.version,
            params: self.params.clone(),
            result: self.result,
        }
    }
    /// Packed C ABI V1 signature. Low byte is arity, bit 8 is bool result, bits 9..16 bool inputs.
    pub fn signature(&self) -> Result<u32, String> {
        self.validate()?;
        let mut bits = self.params.len() as u32 | (u32::from(self.result == UiType::Bool) << 8);
        for (i, t) in self.params.iter().enumerate() {
            bits |= u32::from(*t == UiType::Bool) << (9 + i);
        }
        Ok(bits)
    }
}
pub(super) fn validate_catalog(rows: &[UiFunctionSchema]) -> Result<(), String> {
    let mut keys = std::collections::BTreeSet::new();
    for row in rows {
        row.validate()?;
        if !keys.insert(key(&row.name)) {
            return Err(format!("duplicate UI function {}", row.name));
        }
    }
    Ok(())
}
pub(super) type Callback = Arc<dyn Fn(&[f64]) -> Option<f64> + Send + Sync>;
#[derive(Default)]
pub struct UiFunctions(BTreeMap<u64, (UiFunctionSchema, Callback)>);

mod sealed {
    pub trait Scalar {}
    impl Scalar for bool {}
    impl Scalar for f64 {}
}
pub trait UiScalar: sealed::Scalar {
    const TY: UiType;
    fn read(x: f64) -> Self;
    fn value(self) -> f64;
}
impl UiScalar for f64 {
    const TY: UiType = UiType::Number;
    fn read(x: f64) -> Self {
        x
    }
    fn value(self) -> f64 {
        self
    }
}
impl UiScalar for bool {
    const TY: UiType = UiType::Bool;
    fn read(x: f64) -> Self {
        x != 0.
    }
    fn value(self) -> f64 {
        u8::from(self) as f64
    }
}
pub trait UiCallable<Args>: Send + Sync + 'static {
    fn types() -> (Vec<UiType>, UiType);
    fn invoke(&self, args: &[f64]) -> f64;
}
macro_rules! callable {
    ($($t:ident:$i:tt),*)=>{
        impl<F,R:UiScalar,$($t:UiScalar),*> UiCallable<($($t,)*)> for F
        where F:Fn($($t),*)->R+Send+Sync+'static{
            fn types()->(Vec<UiType>,UiType){(vec![$($t::TY),*],R::TY)}
            fn invoke(&self,_args:&[f64])->f64{self($($t::read(_args[$i])),*).value()}
        }
    }
}
callable!();
callable!(A:0);
callable!(A:0,B:1);
callable!(A:0,B:1,C:2);
callable!(A:0,B:1,C:2,D:3);
callable!(A:0,B:1,C:2,D:3,E:4);
callable!(A:0,B:1,C:2,D:3,E:4,G:5);
callable!(A:0,B:1,C:2,D:3,E:4,G:5,H:6);
callable!(A:0,B:1,C:2,D:3,E:4,G:5,H:6,I:7);
impl UiFunctions {
    pub fn register<F: UiCallable<A>, A>(
        &mut self,
        name: &str,
        version: u32,
        f: F,
    ) -> Result<(), String> {
        let (params, result) = F::types();
        self.register_provider(
            UiFunctionSchema {
                name: name.to_owned(),
                version,
                params,
                result,
                pure: true,
            },
            move |args| Some(f.invoke(args)),
        )
    }
    /// For a trusted host adapter that has checked the provider signature and pins its owner.
    pub fn register_provider(
        &mut self,
        row: UiFunctionSchema,
        f: impl Fn(&[f64]) -> Option<f64> + Send + Sync + 'static,
    ) -> Result<(), String> {
        row.validate()?;
        let slot = self.0.entry(key(&row.name));
        if let std::collections::btree_map::Entry::Vacant(slot) = slot {
            slot.insert((row, Arc::new(f)));
            Ok(())
        } else {
            Err(format!("duplicate UI function {}", row.name))
        }
    }
    pub fn schemas(&self) -> Vec<UiFunctionSchema> {
        self.0.values().map(|(row, _)| row.clone()).collect()
    }
    pub(super) fn link(&self, imports: &[Import]) -> Result<Vec<Callback>, String> {
        imports
            .iter()
            .map(|req| {
                let (row, cb) = self
                    .0
                    .get(&req.id)
                    .ok_or_else(|| format!("missing UI function {}", req.id))?;
                if req != &row.import() {
                    return Err(format!("UI signature mismatch for {}", row.name));
                }
                Ok(cb.clone())
            })
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiFunctionModule {
    pub library: String,
    pub functions: Vec<UiFunctionSchema>,
}
impl UiFunctionModule {
    pub fn parse(value: &serde_json::Value) -> Result<Vec<Self>, String> {
        let modules: Vec<Self> =
            serde_json::from_value(value.clone()).map_err(|e| format!("UiFunctionModules: {e}"))?;
        for module in &modules {
            let path = std::path::Path::new(&module.library);
            if module.functions.is_empty()
                || module.library.is_empty()
                || module.library.contains(':')
                || path
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err(format!("invalid UI function module {}", module.library));
            }
        }
        validate_catalog(
            &modules
                .iter()
                .flat_map(|m| m.functions.iter().cloned())
                .collect::<Vec<_>>(),
        )?;
        Ok(modules)
    }
}
