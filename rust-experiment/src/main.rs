use std::{env, path::Path, sync::atomic::AtomicBool, time::Instant, io};
use xdrive_search_rust::{Workspace, Query, Result};

fn invalid(message:&str)->Box<dyn std::error::Error+Send+Sync>{io::Error::new(io::ErrorKind::InvalidInput,message).into()}
fn run()->Result<()>{
    let args:Vec<String>=env::args().skip(1).collect();
    if args.first().map(String::as_str)==Some("--version"){println!("xdrive-search-rust {}",env!("CARGO_PKG_VERSION"));return Ok(())}
    if args.len()<2{return Err(invalid("Usage: xdrive-search-rust init <new-workspace> | scan <workspace> [--full] | search <workspace> [query] [--category value] [--sort name|dir|size|mtime|ext] [--asc] [--size-from n] [--size-to n] [--date-from unix] [--date-to unix] [--limit n] [--repeat n] | info <workspace>"))}
    let cmd=&args[0]; let path=Path::new(&args[1]);
    if cmd=="init" {
        if args.len()!=2{return Err(invalid("init takes one new workspace path"))}
        let w=Workspace::init(path)?;
        println!("{}",serde_json::json!({"root":w.root(),"database":w.db_path(),"sqlite_version":w.sqlite_version()?}));
        return Ok(())
    }
    let w=Workspace::open(path)?;
    match cmd.as_str(){
        "info" if args.len()==2=>println!("{}",serde_json::json!({"sqlite_version":w.sqlite_version()?,"root":w.root()})),
        "scan" if args.len()==2 || (args.len()==3&&args[2]=="--full")=>{
            let start=Instant::now();
            let stats=w.scan(args.len()==2,&AtomicBool::new(false))?;
            println!("{}",serde_json::json!({"seconds":start.elapsed().as_secs_f64(),"stats":stats}));
        }
        "search"=>{
            let mut q=Query::default();let mut repeat=1usize;
            let mut i=2;
            if args.get(i).is_some_and(|x|!x.starts_with("--")){q.keyword=args[i].clone();i+=1;}
            while i<args.len(){
                let flag=args[i].as_str();i+=1;
                if flag=="--asc"{q.descending=false;continue}
                let value=args.get(i).ok_or_else(||invalid("Missing option value"))?;i+=1;
                match flag{
                    "--category"=>q.category=value.clone(),"--sort"=>q.sort=value.clone(),
                    "--size-from"=>q.size_from=Some(value.parse()?),"--size-to"=>q.size_to=Some(value.parse()?),
                    "--date-from"=>q.date_from=Some(value.parse()?),"--date-to"=>q.date_to=Some(value.parse()?),
                    "--limit"=>q.limit=value.parse()?,"--repeat"=>repeat=value.parse()?,
                    _=>return Err(invalid("Unknown option"))
                }
            }
            if repeat==0||repeat>200{return Err(invalid("repeat must be 1–200"))}
            let mut times=Vec::new();let mut rows=Vec::new();
            for _ in 0..repeat{let t=Instant::now();rows=w.search(&q)?;times.push(t.elapsed().as_secs_f64());}
            println!("{}",serde_json::json!({"seconds":times,"rows":rows}));
        }
        _=>return Err(invalid("Unknown command or arguments"))
    }
    Ok(())
}
fn main(){if let Err(e)=run(){eprintln!("Experiment error: {e}");std::process::exit(1)}}
