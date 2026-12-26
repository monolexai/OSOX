use serde_json::Value;
use std::collections::{HashMap,HashSet};

pub struct Index<'a> {
    pub nodes: Vec<&'a Value>,
    parents: Vec<Option<usize>>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
    ids: HashMap<&'a str,usize>,
}

impl<'a> Index<'a> {
    pub fn new(input:&'a [Value])->Self {
        let mut nodes=Vec::new();let mut parent_ids=Vec::new();let mut ids=HashMap::new();
        let mut stack:Vec<_>=input.iter().rev().map(|node|(node,None)).collect();
        while let Some((node,inherited))=stack.pop() {
            let entry=node.get("entry").unwrap_or(node);
            let id=entry["id"].as_str();
            let parent=entry["parentId"].as_str().or(inherited);
            if let Some(id)=id {
                if ids.contains_key(id) {continue;}
                ids.insert(id,nodes.len());
            }
            nodes.push(node);parent_ids.push(parent);
            if let Some(children)=node["children"].as_array(){stack.extend(children.iter().rev().map(|child|(child,id)));}
        }
        let parents:Vec<_>=parent_ids.iter().map(|id|id.and_then(|id|ids.get(id).copied())).collect();
        let mut children=vec![Vec::new();nodes.len()];let mut roots=Vec::new();
        for (index,parent) in parents.iter().enumerate(){if let Some(parent)=parent {children[*parent].push(index);}else{roots.push(index);}}
        Self{nodes,parents,children,roots,ids}
    }
    pub fn path(&self,leaf:&str)->Option<Vec<&'a Value>> {
        let mut current=Some(*self.ids.get(leaf)?);let mut seen=HashSet::new();let mut path=Vec::new();
        while let Some(index)=current {
            if !seen.insert(index){return None;}
            path.push(self.nodes[index]);current=self.parents[index];
        }
        path.reverse();Some(path)
    }
    pub fn first_path(&self)->Vec<&'a Value> {
        let mut current=self.roots.first().copied();let mut path=Vec::new();let mut seen=HashSet::new();
        while let Some(index)=current {
            if !seen.insert(index){break;}
            path.push(self.nodes[index]);current=self.children[index].first().copied();
        }
        path
    }
    pub fn preorder(&self)->Vec<(&'a Value,usize)> {
        let mut stack:Vec<_>=self.roots.iter().rev().map(|id|(*id,0usize)).collect();
        let mut seen=HashSet::new();let mut result=Vec::new();
        while let Some((index,depth))=stack.pop(){
            if !seen.insert(index){continue;}
            result.push((self.nodes[index],depth));
            stack.extend(self.children[index].iter().rev().map(|child|(*child,depth.saturating_add(1))));
        }
        result
    }
}

