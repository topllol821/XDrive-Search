use rusqlite::{params, params_from_iter, types::Value, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::{cmp::Ordering, collections::HashMap, error::Error, fs, io, path::{Path,PathBuf}, sync::atomic::{AtomicBool,Ordering as AO}, time::{Duration,UNIX_EPOCH}};
pub type Result<T> = std::result::Result<T,Box<dyn Error+Send+Sync>>;
const MARKER: &str = "xdrive-rust-experiment-v0.1\n";
const APP_ID: i64 = 0x58445231;
#[derive(Clone)]
pub struct Workspace { path: PathBuf }
#[derive(Debug,Default,Serialize)]
pub struct ScanStats { pub incremental:bool,pub files:usize,pub added:usize,pub updated:usize,pub removed:usize,pub skipped:usize }
#[derive(Debug,Clone,Serialize)]
pub struct Row { pub name:String,pub path:String,pub dir:String,pub ext:String,pub size:i64,pub mtime:f64 }
#[derive(Clone)]
pub struct Query { pub keyword:String,pub category:String,pub limit:usize,pub size_from:Option<i64>,pub size_to:Option<i64>,pub date_from:Option<f64>,pub date_to:Option<f64>,pub sort:String,pub descending:bool }
impl Default for Query { fn default()->Self { Self{keyword:String::new(),category:"全部".into(),limit:8000,size_from:None,size_to:None,date_from:None,date_to:None,sort:"mtime".into(),descending:true} } }
fn err(s:impl Into<String>)->Box<dyn Error+Send+Sync> { io::Error::new(io::ErrorKind::InvalidInput,s.into()).into() }
fn path_string(p:&Path)->Result<String>{p.to_str().map(str::to_owned).ok_or_else(||err("Non-Unicode path"))}
fn is_link(md:&fs::Metadata)->bool{
 if md.file_type().is_symlink(){return true}
 #[cfg(windows)] { use std::os::windows::fs::MetadataExt; if md.file_attributes() & 0x400 != 0 {return true} }
 false
}
fn plain_dir(p:&Path)->Result<()> {let m=fs::symlink_metadata(p)?;if !m.is_dir()||is_link(&m){return Err(err("Expected plain directory, not link/junction"))}Ok(())}
fn plain_file(p:&Path)->Result<()> {let m=fs::symlink_metadata(p)?;if !m.is_file()||is_link(&m){return Err(err("Expected plain file"))}Ok(())}
impl Workspace {
 // Require NEW directory; only files/ inside this marker workspace can be scanned.
 pub fn init(path:&Path)->Result<Self>{
  fs::create_dir(path)?;
  let w=Self{path:path.canonicalize()?};
  fs::write(w.path.join(".xdrive-rust-test"),MARKER)?;
  fs::create_dir(w.root())?;
  fs::OpenOptions::new().create_new(true).write(true).open(w.db_path())?;
  let c=Connection::open(w.db_path())?;
  c.execute_batch(&format!("PRAGMA application_id={APP_ID}; PRAGMA journal_mode=WAL;"))?;
  c.execute_batch(SCHEMA)?;
  Ok(w)
 }
 pub fn open(path:&Path)->Result<Self>{
  plain_dir(path)?;
  let w=Self{path:path.canonicalize()?};
  let marker=w.path.join(".xdrive-rust-test");
  plain_file(&marker)?;
  if fs::read_to_string(marker)?!=MARKER{return Err(err("Not an experimental workspace"))}
  w.connection()?;Ok(w)
 }
 pub fn root(&self)->PathBuf{self.path.join("files")}
 pub fn db_path(&self)->PathBuf{self.path.join("xdrive-rust-v01.sqlite3")}
 fn connection(&self)->Result<Connection>{
  plain_file(&self.db_path())?;
  for suffix in ["-wal","-shm","-journal"]{
   let p=self.path.join(format!("xdrive-rust-v01.sqlite3{suffix}"));
   match fs::symlink_metadata(p){Ok(m) if !m.is_file()||is_link(&m)=>return Err(err("Invalid SQLite sidecar")),Ok(_)=>{},Err(e) if e.kind()==io::ErrorKind::NotFound=>{},Err(e)=>return Err(e.into())}
  }
  let c=Connection::open_with_flags(self.db_path(),OpenFlags::SQLITE_OPEN_READ_WRITE|OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
  c.busy_timeout(Duration::from_secs(10))?;
  if c.query_row("PRAGMA application_id",[],|r|r.get::<_,i64>(0))?!=APP_ID{return Err(err("Foreign database refused"))}
  Ok(c)
 }
 pub fn sqlite_version(&self)->Result<String>{Ok(self.connection()?.query_row("SELECT sqlite_version()",[],|r|r.get(0))?)}
 pub fn scan(&self,incremental:bool,stop:&AtomicBool)->Result<ScanStats>{
  let root=self.root();plain_dir(&root)?;let root_key=path_string(&root)?;
  let mut c=self.connection()?;c.execute_batch("PRAGMA synchronous=NORMAL;")?;
  let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
  let prev:Option<String>=tx.query_row("SELECT value FROM index_meta WHERE key='root'",[],|r|r.get(0)).optional()?;
  let incr=incremental&&prev.as_deref()==Some(root_key.as_str());
  let mut old=HashMap::<String,(i64,f64)>::new();
  if incr{
   let mut stmt=tx.prepare("SELECT path,size,mtime FROM files")?;
   let rows=stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,f64>(2)?)))?;
   for row in rows{let(p,s,m)=row?;old.insert(p,(s,m));}
  }else{tx.execute("DELETE FROM files",[])?;}
  let mut stats=ScanStats{incremental:incr,..Default::default()};
  {
   let mut insert=tx.prepare("INSERT INTO files(name,name_lower,path,dir,ext,size,mtime) VALUES (?1,?2,?3,?4,?5,?6,?7)")?;
   let mut update=tx.prepare("UPDATE files SET name=?1,name_lower=?2,dir=?3,ext=?4,size=?5,mtime=?6 WHERE path=?7")?;
   let mut delete=tx.prepare("DELETE FROM files WHERE path=?1")?;
   let mut stack=vec![root.clone()];
   while let Some(dir)=stack.pop(){
    cancelled(stop)?;plain_dir(&dir)?;let ds=path_string(&dir)?;
    for entry in fs::read_dir(&dir)?{
     cancelled(stop)?;let entry=entry?;let name=entry.file_name().into_string().map_err(|_|err("Non-Unicode filename"))?;
     let p=entry.path();let md=fs::symlink_metadata(&p)?;
     if is_link(&md){stats.skipped+=1;continue}
     if md.is_dir(){if excluded_dir(&name){stats.skipped+=1}else{stack.push(p)};continue}
     if !md.is_file()||excluded_file(&name){stats.skipped+=1;continue}
     let full=path_string(&p)?;let ext=extension(&name);let lower=name.to_lowercase();let size=i64::try_from(md.len())?;
     let mtime=match md.modified()?.duration_since(UNIX_EPOCH){Ok(d)=>d.as_secs_f64(),Err(e)=>-e.duration().as_secs_f64()};
     match old.remove(&full){
      Some((s,m)) if s==size&&m==mtime=>{},
      Some(_)=>{update.execute(params![name,lower,ds,ext,size,mtime,full])?;stats.updated+=1;}
      None=>{insert.execute(params![name,lower,full,ds,ext,size,mtime])?;stats.added+=1;}
     }
     stats.files+=1;
    }
   }
   cancelled(stop)?;plain_dir(&root)?;if let Some(entry)=fs::read_dir(&root)?.next(){entry?;}
   stats.removed=old.len();
   for p in old.keys(){cancelled(stop)?;delete.execute([p])?;}
  }
  cancelled(stop)?;tx.execute("INSERT OR REPLACE INTO index_meta(key,value) VALUES ('root',?1)",[root_key])?;tx.commit()?;Ok(stats)
 }
 pub fn search(&self,q:&Query)->Result<Vec<Row>>{
  let con=self.connection()?;con.create_collation("NATURAL_NAME",natural_compare)?;
  let mut filters=Vec::<String>::new();let mut values=Vec::<Value>::new();
  for t in q.keyword.to_lowercase().split_whitespace(){
   let pat=like_pattern(t);
   let fts=t.chars().count()>=3&&!t.chars().any(|c|"*?%_\\".contains(c));
   let use_fts=if fts{
    con.query_row("SELECT count(*) FROM (SELECT rowid FROM files_fts WHERE name_lower LIKE ?1 LIMIT 1025)",[format!("%{t}%")],|r|r.get::<_,i64>(0))?<=1024
   }else{false};
   filters.push(if use_fts{"id IN (SELECT rowid FROM files_fts WHERE name_lower LIKE ?)".into()}else{"name_lower LIKE ? ESCAPE '\\'".into()});values.push(pat.into());
  }
  if let Some(exts)=category_extensions(&q.category)?{
   filters.push(format!("ext IN ({})",std::iter::repeat("?").take(exts.len()).collect::<Vec<_>>().join(",")));
   values.extend(exts.iter().map(|e|Value::Text((*e).into())));
  }
  if q.date_from.is_some_and(|v|!v.is_finite())||q.date_to.is_some_and(|v|!v.is_finite()){return Err(err("Invalid date"))}
  for (condition,value) in [("mtime >= ?",q.date_from.map(Value::Real)),("mtime <= ?",q.date_to.map(Value::Real)),("size >= ?",q.size_from.map(Value::Integer)),("size <= ?",q.size_to.map(Value::Integer))]{if let Some(v)=value{filters.push(condition.into());values.push(v);}}
  let sort=match q.sort.as_str(){"name"=>"name COLLATE NATURAL_NAME","dir"=>"dir COLLATE NATURAL_NAME","size"=>"size","mtime"=>"mtime","ext"=>"ext COLLATE NATURAL_NAME",_=>return Err(err("Invalid sort"))};
  let filter=if filters.is_empty(){String::new()}else{format!(" WHERE {}",filters.join(" AND "))};
  let direction=if q.descending{"DESC"}else{"ASC"};
  let sql=format!("SELECT name,path,dir,ext,size,mtime FROM files{filter} ORDER BY {sort} {direction},path COLLATE NOCASE ASC,id ASC LIMIT ?");
  values.push(Value::Integer(q.limit.min(8000) as i64));
  let mut stmt=con.prepare(&sql)?;
  let rows=stmt.query_map(params_from_iter(values.iter()),|r|Ok(Row{name:r.get(0)?,path:r.get(1)?,dir:r.get(2)?,ext:r.get(3)?,size:r.get(4)?,mtime:r.get(5)?}))?;
  Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
 }
}
fn cancelled(stop:&AtomicBool)->Result<()>{if stop.load(AO::Relaxed){Err(io::Error::new(io::ErrorKind::Interrupted,"Scan cancelled; index retained").into())}else{Ok(())}}
fn extension(n:&str)->String{Path::new(n).extension().and_then(|x|x.to_str()).filter(|x|!x.is_empty()).map(|x|format!(".{}",x.to_lowercase())).unwrap_or_default()}
fn excluded_dir(n:&str)->bool{n.starts_with('.')||["$RECYCLE.BIN","System Volume Information","$Recycle.Bin","__pycache__","node_modules"].contains(&n)}
fn excluded_file(n:&str)->bool{["Thumbs.db","desktop.ini","ehthumbs.db",".DS_Store"].contains(&n)||n.starts_with("~$")||n.starts_with(".~")||[".tmp",".log",".bak",".swp",".lock",".lck"].contains(&extension(n).as_str())}
fn like_pattern(t:&str)->String{let mut s="%".to_owned();for c in t.chars(){match c{'*'=>s.push('%'),'?'=>s.push('_'),'\\'|'%'|'_'=>{s.push('\\');s.push(c)},_=>s.push(c)}}s.push('%');s}
fn category_extensions(category:&str)->Result<Option<&'static [&'static str]>>{
 let exts:&'static [&'static str]=match category{
 "全部"=>return Ok(None),
 "3D圖"=>&[".sldprt",".sldasm",".sldprtdot",".sldasmdot",".prt",".asm",".step",".stp",".iges",".igs",".x_t",".x_b",".stl",".obj",".fbx",".3dm",".skp",".max",".ipt",".iam",".catpart",".catproduct"],
 "2D圖"=>&[".dwg",".dxf",".dwf",".dwt",".pdf",".ai",".psd",".cdr",".svg",".slddrw",".slddrt",".drwdot"],
 "Excel"=>&[".xls",".xlsx",".xlsm",".csv"],"PPT"=>&[".ppt",".pptx",".pptm"],"Word"=>&[".doc",".docx",".docm"],
 "PDF"=>&[".pdf"],"圖片"=>&[".jpg",".jpeg",".png",".bmp",".tif",".tiff",".gif",".webp"],_=>return Err(err("Invalid category"))};
 Ok(Some(exts))
}
fn natural_tokens(s:&str)->Vec<(bool,String)>{
 let mut out=Vec::new();let mut digits=false;let mut chunk=String::new();
 for c in s.chars(){let d=c.is_ascii_digit();if d!=digits{out.push((digits,std::mem::take(&mut chunk)));digits=d;}chunk.extend(c.to_lowercase());}
 out.push((digits,chunk));if digits{out.push((false,String::new()));}out
}
fn natural_compare(a:&str,b:&str)->Ordering{
 let a=natural_tokens(a);let b=natural_tokens(b);
 for ((ad,av),(bd,bv)) in a.iter().zip(b.iter()){
  let ord=ad.cmp(bd).then_with(||if *ad{let aa=av.trim_start_matches('0');let bb=bv.trim_start_matches('0');aa.len().cmp(&bb.len()).then_with(||aa.cmp(bb))}else{av.cmp(bv)});
  if ord!=Ordering::Equal{return ord}
 }
 a.len().cmp(&b.len())
}
const SCHEMA:&str="
BEGIN IMMEDIATE;
CREATE TABLE files(id INTEGER PRIMARY KEY,name TEXT NOT NULL,name_lower TEXT NOT NULL,path TEXT NOT NULL UNIQUE,dir TEXT NOT NULL,ext TEXT NOT NULL,size INTEGER NOT NULL,mtime REAL NOT NULL);
CREATE INDEX idx_name_lower ON files(name_lower);
CREATE INDEX idx_ext ON files(ext);
CREATE INDEX idx_dir ON files(dir);
CREATE INDEX idx_mtime ON files(mtime);
CREATE TABLE index_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
CREATE VIRTUAL TABLE files_fts USING fts5(name_lower,content='files',content_rowid='id',tokenize='trigram');
CREATE TRIGGER files_ai AFTER INSERT ON files BEGIN INSERT INTO files_fts(rowid,name_lower) VALUES(new.id,new.name_lower); END;
CREATE TRIGGER files_ad AFTER DELETE ON files BEGIN INSERT INTO files_fts(files_fts,rowid,name_lower) VALUES('delete',old.id,old.name_lower); END;
CREATE TRIGGER files_au AFTER UPDATE ON files BEGIN INSERT INTO files_fts(files_fts,rowid,name_lower) VALUES('delete',old.id,old.name_lower); INSERT INTO files_fts(rowid,name_lower) VALUES(new.id,new.name_lower); END;
COMMIT;";
#[cfg(test)]
mod tests{
 use super::*;
 fn workspace()->(PathBuf,Workspace){let path=std::env::temp_dir().join(format!("xdrive-rust-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));let ws=Workspace::init(&path).unwrap();(path,ws)}
 #[test]fn scan_search_incremental_rollback(){
  let(path,w)=workspace();
  fs::write(w.root().join("減速機 2.SLDPRT"),b"aa").unwrap();
  fs::write(w.root().join("減速機 10.SLDPRT"),b"bbb").unwrap();
  fs::write(w.root().join("減速機_%_100.pdf"),b"pdf").unwrap();
  fs::write(w.root().join("ignore.tmp"),b"x").unwrap();
  let stop=AtomicBool::new(false);let full=w.scan(true,&stop).unwrap();assert_eq!((full.files,full.added,full.skipped),(3,3,1));
  let q=Query{keyword:"減速機 sld*".into(),category:"3D圖".into(),sort:"name".into(),descending:false,..Default::default()};
  assert_eq!(w.search(&q).unwrap().iter().map(|r|r.name.clone()).collect::<Vec<_>>(),["減速機 2.SLDPRT","減速機 10.SLDPRT"]);
  assert_eq!(w.search(&Query{keyword:"_%_".into(),..Default::default()}).unwrap().len(),1);
  let unchanged=w.scan(true,&stop).unwrap();assert!(unchanged.incremental&&unchanged.added==0&&unchanged.updated==0&&unchanged.removed==0);
  fs::write(w.root().join("減速機 2.SLDPRT"),b"updated").unwrap();fs::remove_file(w.root().join("減速機 10.SLDPRT")).unwrap();fs::write(w.root().join("new.dwg"),b"new").unwrap();
  stop.store(true,AO::Relaxed);assert!(w.scan(true,&stop).is_err());assert_eq!(w.search(&q).unwrap().len(),2);
  stop.store(false,AO::Relaxed);let updated=w.scan(true,&stop).unwrap();assert_eq!((updated.added,updated.updated,updated.removed),(1,1,1));
  assert_eq!(w.search(&Query{category:"3D圖".into(),size_from:Some(7),..Default::default()}).unwrap().len(),1);
  fs::rename(w.root(),path.join("files-missing")).unwrap();assert!(w.scan(true,&stop).is_err());assert_eq!(w.search(&Query::default()).unwrap().len(),3);
  fs::remove_dir_all(path).unwrap();
 }
 #[test]fn rejects_existing_and_foreign(){let(path,_)=workspace();assert!(Workspace::init(&path).is_err());fs::write(path.join(".xdrive-rust-test"),"wrong").unwrap();assert!(Workspace::open(&path).is_err());fs::remove_dir_all(path).unwrap();}
}
