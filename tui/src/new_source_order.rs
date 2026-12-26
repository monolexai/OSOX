use std::collections::BTreeMap;

pub(crate) fn source_owned(group: Option<&str>) -> bool {
    group.and_then(|group| group.strip_prefix("source-order:"))
        .is_some_and(|suffix| !suffix.is_empty())
}

pub(crate) fn preserve_source_order(order: &mut [usize], groups: &[Option<&str>], source_order: &[usize]) {
    let mut owned: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, group) in groups.iter().copied().enumerate() {
        if let Some(group) = group.filter(|group| source_owned(Some(group))) {
            owned.entry(group).or_default().push(index);
        }
    }
    for (group, mut source) in owned {
        source.sort_by_key(|&index| source_order[index]);
        let positions = order.iter().enumerate().filter_map(|(slot, &index)|
            (groups[index] == Some(group)).then_some(slot)).collect::<Vec<_>>();
        for (slot, index) in positions.into_iter().zip(source) { order[slot] = index; }
    }
}

