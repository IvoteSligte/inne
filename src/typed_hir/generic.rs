use super::*;

pub(super) fn extract_generic_constraints(
    value_type: &Type,
    value_span: Span,
    def_type: &Type,
    def_span: Span,
    constraints: &mut GenericConstraints,
) {
    macro_rules! extract {
        ($value:expr, $def:expr) => {
            extract_generic_constraints($value, value_span, $def, def_span, constraints)
        };
    }
    if !value_type.is_known() || !def_type.is_known() {
        return;
    }
    match (value_type, def_type) {
        (Type::Generic(generic_id), _) => {
            constraints
                .entry(*generic_id)
                .or_default()
                .push((def_type.clone(), def_span));
        }
        (Type::List(value_element), Type::List(def_element)) => {
            extract!(value_element, def_element)
        }
        (
            Type::Map {
                key: value_key,
                value: value_value,
            },
            Type::Map {
                key: def_key,
                value: def_value,
            },
        ) => {
            extract!(value_key, def_key);
            extract!(value_value, def_value);
        }
        (
            Type::Named {
                id: value_id,
                generics: value_generics,
            },
            Type::Named {
                id: def_id,
                generics: def_generics,
            },
        ) if *value_id != TypeId::UNKNOWN && value_id == def_id => {
            for (value_generic, def_generic) in std::iter::zip(value_generics, def_generics) {
                extract!(value_generic, def_generic);
            }
        }
        _ => {}
    }
}

/// Calls `func` for every generic in `r#type`.
pub(super) fn foreach_generic(r#type: &Type, func: &mut impl FnMut(GenericId)) {
    match r#type {
        Type::List(element) => foreach_generic(element, func),
        Type::Map { key, value } => {
            foreach_generic(key, func);
            foreach_generic(value, func);
        }
        Type::Named { id: _, generics } => generics
            .iter()
            .for_each(|generic| foreach_generic(generic, func)),
        Type::Generic(generic_id) => func(*generic_id),
        _ => {}
    }
}

pub(super) fn substitute_generics_in_place(r#type: &mut Type, resolved: &[Type]) {
    let substitute = |r#type| substitute_generics_in_place(r#type, resolved);
    match r#type {
        Type::List(element) => substitute(element),
        Type::Map { key, value } => {
            substitute(key);
            substitute(value);
        }
        Type::Named { id: _, generics } => {
            generics.iter_mut().for_each(|generic| substitute(generic))
        }
        Type::Generic(generic_id) => *r#type = resolved[generic_id.get()].clone(),
        _ => {}
    }
}

#[must_use]
pub(super) fn substitute_generics(r#type: &Type, resolved: &[Type]) -> Type {
    let mut r#type = r#type.clone();
    substitute_generics_in_place(&mut r#type, resolved);
    r#type
}

pub(super) type GenericConstraints = HashMap<GenericId, Vec<(Type, Span)>>;
