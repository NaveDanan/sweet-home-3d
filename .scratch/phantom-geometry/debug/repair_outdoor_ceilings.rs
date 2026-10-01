use std::{fs::File, io::Read, path::PathBuf};
use sh3d_io::{read_home_xml, content_sources_from_archive, save_sh3d, Sh3dContentMode, Sh3dWriteOptions};
fn main() -> Result<(),Box<dyn std::error::Error>> {
    let args:Vec<_>=std::env::args().skip(1).collect();
    let source=PathBuf::from(&args[0]);
    let target=PathBuf::from(&args[1]);
    assert_ne!(source,target,"repair must write a separate copy");
    assert!(!target.exists(),"do not overwrite an existing home");
    let mut zip=zip::ZipArchive::new(File::open(&source)?)?;
    let mut xml=String::new();zip.by_name("Home.xml")?.read_to_string(&mut xml)?;
    let mut home=read_home_xml(xml.as_bytes())?.home;
    let before=home.clone();
    for id in &args[2..] {
        let room=home.rooms.iter_mut().find(|r|r.id.as_str()==id).ok_or("room not found")?;
        assert!(room.ceiling_visible);
        room.ceiling_visible=false;
        println!("Disabled outdoor ceiling {id}; floor and room outline retained");
    }
    let mut sources=content_sources_from_archive(&home,&source)?;
    // Recent test saves can still contain a generated preference texture as
    // a local file URL. Embed its existing bytes in this portable repair.
    for value in xml.split(['\'', '"']).filter(|v|v.starts_with("file://")) {
        let content=sh3d_content::ContentRef::parse_url(value)?;
        content.read_bytes()?;
        sources.insert(value.to_owned(),content);
    }
    let options=Sh3dWriteOptions {content:Sh3dContentMode::IncludeAllContent(sources),..Default::default()};
    save_sh3d(&target,&home,&options)?;
    let mut roundtrip=sh3d_io::read_home(File::open(&target)?)?.home;
    // Saving makes content locators portable; restore their source identity
    // before asserting that the edit changed only the requested ceiling flags.
    sh3d_io::restore_saved_content_locators(&mut roundtrip,&home);
    assert_eq!(roundtrip,home,"saved home must preserve all model data");
    let mut restored=home.clone();
    for id in &args[2..] { restored.rooms.iter_mut().find(|r|r.id.as_str()==id).unwrap().ceiling_visible=true; }
    assert_eq!(restored,before);
    println!("Verified portable copy {}",target.display());
    Ok(())
}
