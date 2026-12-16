//! Read-only initrd filesystem. Names and file data borrow the immutable image.
//! Node 0 is root. Children keep archive insertion order; no heap or recursion.
pub const MAX_NODES: usize = 64;
type Result<T> = core::result::Result<T, &'static str>;

#[derive(Clone, Copy)]
struct Node<'a> {
    parent: usize,
    name: &'a [u8],
    // None is a directory; Some(&[]) is an empty regular file.
    data: Option<&'a [u8]>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DirEntry<'a> {
    pub name: &'a [u8],
    pub is_dir: bool,
    pub size: usize,
}

#[derive(Clone, Copy, Default)]
pub struct Dir(usize);

#[derive(Clone)]
pub struct RamFs<'a> {
    nodes: [Node<'a>; MAX_NODES],
    used: usize,
}

fn components(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    path.split(|&b| b == b'/')
        .filter(|s| !s.is_empty() && *s != b".")
}

impl<'a> RamFs<'a> {
    pub fn mount(image: &'a [u8]) -> Result<Self> {
        let root = Node {
            parent: 0,
            name: b"",
            data: None,
        };
        let mut fs = Self {
            nodes: [root; MAX_NODES],
            used: 1,
        };
        crate::tar_ustar::walk(image, |prefix, name, data| {
            if data.is_some() && (name.ends_with(b"/") || name.ends_with(b"/.") || name == b".") {
                return Err("ramfs: invalid file name");
            }
            let mut parts = components(prefix).chain(components(name)).peekable();
            let mut parent = 0;
            while let Some(part) = parts.next() {
                if part == b".." {
                    return Err("ramfs: parent traversal");
                }
                let contents = if parts.peek().is_none() { data } else { None };
                if let Some(i) = fs.child(parent, part) {
                    if fs.nodes[i].data.is_some() || contents.is_some() {
                        return Err("ramfs: duplicate or conflicting path");
                    }
                    parent = i;
                } else {
                    if fs.used == MAX_NODES {
                        return Err("ramfs: node limit");
                    }
                    fs.nodes[fs.used] = Node {
                        parent,
                        name: part,
                        data: contents,
                    };
                    parent = fs.used;
                    fs.used += 1;
                }
            }
            Ok(())
        })?;
        Ok(fs)
    }

    fn child(&self, parent: usize, name: &[u8]) -> Option<usize> {
        (1..self.used).find(|&i| self.nodes[i].parent == parent && self.nodes[i].name == name)
    }

    fn resolve(&self, cwd: Dir, path: &[u8]) -> Result<usize> {
        if path.is_empty() || path.contains(&0) {
            return Err("ramfs: invalid path");
        }
        let mut i = if path.starts_with(b"/") { 0 } else { cwd.0 };
        if i >= self.used {
            return Err("ramfs: invalid directory");
        }
        for part in path.split(|&b| b == b'/') {
            if self.nodes[i].data.is_some() {
                return Err("ramfs: not a directory");
            }
            match part {
                b"" | b"." => continue,
                b".." => i = self.nodes[i].parent,
                _ => i = self.child(i, part).ok_or("ramfs: not found")?,
            }
        }
        Ok(i)
    }

    pub fn read(&self, path: &[u8]) -> Result<&'a [u8]> {
        self.read_at(Dir::default(), Self::absolute(path)?)
    }

    fn absolute(path: &[u8]) -> Result<&[u8]> {
        if !path.starts_with(b"/") || path.split(|&c| c == b'/').any(|p| p == b"..") {
            return Err("ramfs: invalid path");
        }
        Ok(path)
    }

    pub fn read_at(&self, cwd: Dir, path: &[u8]) -> Result<&'a [u8]> {
        self.nodes[self.resolve(cwd, path)?]
            .data
            .ok_or("ramfs: is a directory")
    }

    pub fn read_dir(&self, path: &[u8]) -> Result<impl Iterator<Item = DirEntry<'a>> + '_> {
        self.read_dir_at(Dir::default(), Self::absolute(path)?)
    }

    pub fn directory(&self, cwd: Dir, path: &[u8]) -> Result<Dir> {
        let i = self.resolve(cwd, path)?;
        if self.nodes[i].data.is_some() {
            return Err("ramfs: not a directory");
        }
        Ok(Dir(i))
    }

    pub fn read_dir_at(
        &self,
        cwd: Dir,
        path: &[u8],
    ) -> Result<impl Iterator<Item = DirEntry<'a>> + '_> {
        let Dir(i) = self.directory(cwd, path)?;
        Ok(self.nodes[1..self.used]
            .iter()
            .filter(move |n| n.parent == i)
            .map(|n| DirEntry {
                name: n.name,
                is_dir: n.data.is_none(),
                size: n.data.map_or(0, <[u8]>::len),
            }))
    }
}
