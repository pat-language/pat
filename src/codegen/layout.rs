//! Enum layouts (typed MIR, docs/design/typed-mir.md): an enum value in
//! the compiled code is a tag and payload words in a stack slot, not a
//! box; a tuple of scalars and a small `@copy` class are one-variant
//! layouts of their fields. Shared by both backends; each lowers the
//! operations itself.

use super::{value_repr_of_type, Repr};
use crate::ast::TypeExpr;
use crate::check::Type;
use std::collections::HashMap;

/// An enum type's layout: its variants (the tag is the index) and the
/// representation of each field, a word each. A field is a scalar's bits
/// or a box pointer (an enum field is stored boxed). `nullable`: an
/// `Option` of a box — one word, NULL for `None`, no tag. `class`: a
/// small `@copy` class (`enum_name` its name) — its fields' words and no
/// tag, word `i` at offset `8 * i` as in its box's field slots (runtime.c,
/// ClassData.values), so a box's slots read as the aggregate in place.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub enum_name: String,
    pub variants: Vec<(String, Vec<Repr>)>,
    pub words: usize,
    pub nullable: bool,
    pub class: bool,
}

/// The most fields a `@copy` class by value has (spec/types.md): its
/// aggregate is at most four words, a copy four loads and stores.
pub(crate) const COPY_CLASS_WORDS: usize = 4;

impl Layout {
    /// Does the aggregate start with a tag word (not an `Option` of a box,
    /// not a class)?
    pub fn tagged(&self) -> bool {
        !(self.nullable || self.class)
    }

    /// A tuple (not an enum): boxed as a tuple.
    pub fn is_tuple(&self) -> bool {
        self.enum_name == "tuple"
    }

    /// A simd's (`simd:<lane>:<N>`): its lanes packed in the words, no
    /// box among them; its type.
    pub fn simd_type(&self) -> Option<Type> {
        let mut parts = self.enum_name.strip_prefix("simd:")?.split(':');
        let lane = match parts.next()? {
            "int" => Type::Int,
            "float" => Type::Float,
            k => Type::Num(crate::num::Num::from_name(k)?),
        };
        let n: u64 = parts.next()?.parse().ok()?;
        Some(Type::Simd(Box::new(lane), Box::new(Type::Const(n as _))))
    }

    pub fn tag_of(&self, variant: &str) -> Option<i64> {
        self.variants.iter().position(|(v, _)| v == variant).map(|i| i as i64)
    }

    /// The slot's size in bytes: the tag (when tagged), the words.
    pub fn bytes(&self) -> u32 {
        8 * (self.words + self.tagged() as usize) as u32
    }

    /// The byte offset of payload word `i`.
    pub fn word_offset(&self, i: usize) -> i32 {
        8 * (i + self.tagged() as usize) as i32
    }

    /// The representation of field `i` of a variant.
    pub fn field(&self, variant: &str, i: usize) -> Option<Repr> {
        self.variants.iter().find(|(v, _)| v == variant).and_then(|(_, f)| f.get(i).copied())
    }

    /// The tags whose variant holds a box in word `i`.
    pub fn box_tags(&self, i: usize) -> Vec<i64> {
        self.variants
            .iter()
            .enumerate()
            .filter(|(_, (_, fields))| fields.get(i) == Some(&Repr::Boxed))
            .map(|(t, _)| t as i64)
            .collect()
    }
}

/// The layouts of a module's enum types, by id (`Repr::Enum(id)`).
#[derive(Default)]
pub(crate) struct Layouts {
    /// each user enum: its type parameters and variants
    enums: HashMap<String, (Vec<String>, Vec<(String, Vec<TypeExpr>)>)>,
    /// each small `@copy` class (by its instance name): its fields' words
    classes: HashMap<String, Vec<Repr>>,
    pub list: Vec<Layout>,
    /// a `simd[T, N]` is an aggregate of its packed lanes (the LLVM
    /// backend's vector registers; a box elsewhere)
    pub simd: bool,
}

impl Layouts {
    /// The layouts of the LLVM backend: a simd an aggregate too.
    pub fn with_simd() -> Layouts {
        Layouts { simd: true, ..Default::default() }
    }

    /// Register a user enum's declaration.
    pub fn declare(&mut self, def: &crate::ast::EnumDef) {
        let params = def.type_params.iter().map(|p| p.name.clone()).collect();
        let variants = def.variants.iter().map(|v| (v.name.clone(), v.payload.clone())).collect();
        self.enums.insert(def.name.clone(), (params, variants));
    }

    /// Register a class by value: a `@copy` class without a `drop`
    /// method or type parameters whose fields are each a scalar stored raw
    /// (int, float, bool, char, a fixed-width number but the two half
    /// floats), one to `COPY_CLASS_WORDS` of them. Any other class stays a
    /// box.
    pub fn declare_class(&mut self, def: &crate::ast::ClassDef, has_drop: bool) {
        if has_drop || !def.type_params.is_empty() || !def.decorators.iter().any(|d| d.name == "copy") {
            return;
        }
        let fields: Vec<Repr> = def.fields.iter().map(|f| super::repr_of_type_expr(&Some(f.ty.clone()))).collect();
        if fields.is_empty() || fields.len() > COPY_CLASS_WORDS || !fields.iter().all(|r| r.field_raw()) {
            return;
        }
        self.classes.insert(def.name.clone(), fields);
    }

    /// Is this the layout of a class by value?
    pub fn is_class(&self, id: u32) -> bool {
        self.get(id).class
    }

    /// The layout id of an enum type (through `ref` / `own`), a tuple's,
    /// a class by value's, registered on first use; None for any other
    /// type.
    pub fn of(&mut self, t: &Type) -> Option<u32> {
        let (enum_name, variants): (&str, Vec<(String, Vec<Repr>)>) = match t {
            Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => return self.of(x),
            Type::Class(n, args) => {
                let inst = super::class_instance_name(n, args);
                let name = if self.classes.contains_key(&inst) { inst } else { n.clone() };
                let fields = self.classes.get(&name)?.clone();
                let layout = Layout { enum_name: name.clone(), variants: vec![(name, fields.clone())], words: fields.len(), nullable: false, class: true };
                return Some(self.intern(layout));
            }
            Type::Option(x) => ("Option", vec![("None".to_string(), vec![]), ("Some".to_string(), vec![field_repr(x)])]),
            Type::Result(a, b) => ("Result", vec![("Ok".to_string(), vec![field_repr(a)]), ("Err".to_string(), vec![field_repr(b)])]),
            Type::Enum(name, args) => {
                let (params, vs) = self.enums.get(name)?;
                let subst: HashMap<&str, &Type> = params.iter().map(|p| p.as_str()).zip(args.iter()).collect();
                let vs = vs.iter().map(|(v, ps)| (v.clone(), ps.iter().map(|p| expr_field_repr(p, &subst)).collect())).collect();
                (name.as_str(), vs)
            }
            // a tuple: one variant, its fields (a tag word that stays 0); a
            // box at the dynamic edges is a tuple box
            Type::Tuple(ts) if !ts.is_empty() => {
                ("tuple", vec![("tuple".to_string(), ts.iter().map(field_repr).collect())])
            }
            Type::Simd(lane, n) if self.simd => {
                let (name, bytes) = match &**lane {
                    Type::Int => ("int", 8),
                    Type::Float => ("float", 8),
                    Type::Num(k) if !matches!(k, crate::num::Num::F16 | crate::num::Num::BF16) => (k.name(), k.bytes() as usize),
                    _ => return None,
                };
                // every lane count (1 to 64): a vector of the lower IR,
                // src/lir, of any width
                let Type::Const(n) = **n else { return None };
                if !(1..=64).contains(&n) {
                    return None;
                }
                let words = ((bytes * n as usize).div_ceil(8)).max(1);
                let layout = Layout {
                    enum_name: format!("simd:{}:{}", name, n),
                    variants: vec![("simd".to_string(), vec![Repr::Int; words])],
                    words,
                    nullable: false,
                    class: false,
                };
                return Some(self.intern(layout));
            }
            _ => return None,
        };
        // one id per layout: two types of one shape (`Option[str]`, the
        // `Option` of a `None` not yet resolved) share it
        let words = variants.iter().map(|(_, f)| f.len()).max().unwrap_or(0);
        // (the builtin Option's: a program's own enum named `Option` is
        // another shape)
        let nullable = matches!(t, Type::Option(_)) && variants.get(1).and_then(|(_, f)| f.first()) == Some(&Repr::Boxed);
        let layout = Layout { enum_name: enum_name.to_string(), variants, words, nullable, class: false };
        Some(self.intern(layout))
    }

    /// A layout's id, registered on first use.
    fn intern(&mut self, layout: Layout) -> u32 {
        if let Some(id) = self.list.iter().position(|l| *l == layout) {
            return id as u32;
        }
        self.list.push(layout);
        self.list.len() as u32 - 1
    }

    /// The layout of a `Result` whose `Ok` field has this representation
    /// (the error a box): the one `of` gives a `Result[T, E]` of it.
    pub fn result_of_field(&mut self, ok: Repr) -> u32 {
        let layout = Layout {
            enum_name: "Result".to_string(),
            variants: vec![("Ok".to_string(), vec![ok]), ("Err".to_string(), vec![Repr::Boxed])],
            words: 1,
            nullable: false,
            class: false,
        };
        self.intern(layout)
    }

    /// The layout of an id `of` (or `result_of_field`) gave; an id from
    /// elsewhere is the compiler's bug, named as such.
    pub fn get(&self, id: u32) -> &Layout {
        match self.list.get(id as usize) {
            Some(l) => l,
            None => panic!("layout id {} was never registered ({} layouts)", id, self.list.len()),
        }
    }
}

/// A field's word: a scalar's representation, else a box (an enum
/// field included).
fn field_repr(t: &Type) -> Repr {
    value_repr_of_type(t)
}

/// A declared payload type's word, its type parameters substituted.
fn expr_field_repr(t: &TypeExpr, subst: &HashMap<&str, &Type>) -> Repr {
    match t {
        TypeExpr::Ref(x) | TypeExpr::MutRef(x) | TypeExpr::Own(x) => expr_field_repr(x, subst),
        TypeExpr::Name(n) => match subst.get(n.as_str()) {
            Some(arg) => field_repr(arg),
            None => match n.as_str() {
                "int" => Repr::Int,
                "float" => Repr::Float,
                "bool" => Repr::Bool,
                "char" => Repr::Char,
                other => crate::num::ALL
                    .iter()
                    .find(|k| k.name() == other)
                    .map(|k| field_repr(&Type::Num(*k)))
                    .unwrap_or(Repr::Boxed),
            },
        },
        _ => Repr::Boxed,
    }
}
