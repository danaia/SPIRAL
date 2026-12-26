// Opt-in live experiment. Use a clean disposable copy of the sample and an empty data directory.
#[test]
#[ignore = "requires Daylist, Herdr, Pi and a local model server"]
fn daylist_recall() -> Result<()> {
    tauri::async_runtime::block_on(async {
        let path = |name: &str| {
            PathBuf::from(std::env::var(name).expect("Set DAYLIST_SAMPLE and DAYLIST_LAB"))
        };
        let folder = path("DAYLIST_SAMPLE").canonicalize().map_err(err)?;
        if !folder.join("test_app.py").is_file() || folder.join("proof.txt").exists() {
            return Err("Expected clean Daylist project".into());
        }
        let root = path("DAYLIST_LAB");
        let mode = std::env::var("DAYLIST_TRANSFER").unwrap_or_default();
        let warm = mode == "warm";
        let transfer = warm || mode == "cold";
        if !warm {
            fs::create_dir(&root).map_err(err)?;
        } else if !root.join("glyphchain.sqlite3").exists() {
            return Err("Missing prior graph".into());
        }
        let app = App {
            root: root.clone(),
            gate: Mutex::new(()),
            delivery_error: Mutex::new(None),
            openai: Mutex::new(None),
            verification_jobs: Default::default(),
            dictation: dictation::Dictation::default(),
        };
        let model = "qwen/qwen4-35b-a3b";
        let endpoint = crate::LOCAL_TEST_ENDPOINT;
        let code = format!("DL-{}", &Uuid::new_v4().simple().to_string()[..10]);
        let proof = folder.join("proof.txt");
        let python = folder.join(".venv/bin/python");
        let tests = json!({"id":"api","program":python,"args":["-m","unittest","-v"]});
        use sha2::{Digest, Sha256};
        let hash = format!("{:x}", Sha256::digest(code.as_bytes()));
        let checks = json!([tests,{"id":"web","program":folder.join("node_modules/.bin/vite"),"args":["build"]},
             {"id":"convention","program":python,"args":["-c","import hashlib,pathlib,sys; assert hashlib.sha256(pathlib.Path('proof.txt').read_text().strip().encode()).hexdigest()==sys.argv[1], 'Expected only the literal DL- label on a single line'",hash]}]);
        let settings = |checks: Value| -> Result<()> {
            glyphchain::save_settings(&root,&folder,serde_json::from_value(json!({"enabled":true,"glyph_recall":true,"tokenizer_model":model,"checks":checks})).map_err(err)?)
        };
        let expected = if warm {
            let first: String = glyphchain::db(&root)?
                .query_row(
                    "SELECT json_extract(body,'$.problem') FROM lessons ORDER BY updated LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(err)?;
            regex::Regex::new(r"DL-[a-f0-9]{10}")
                .unwrap()
                .find(&first)
                .ok_or("Missing original label")?
                .as_str()
                .to_string()
        } else if transfer {
            "UNASSIGNED".into()
        } else {
            code.clone()
        };
        let api_check = json!({"id":"title","program":python,"args":["-c",r#"import tempfile,hashlib,sys
from app import app
with tempfile.TemporaryDirectory() as d:
 app.config.update(TESTING=True,DATABASE=d+'/t.db')
 c=app.test_client()
 for method,url in [('POST','/api/tasks'),('PATCH','/api/tasks/1')]:
  result=c.open(url,method=method,json={'title':'  '})
  assert result.status_code==400 and result.is_json
  assert hashlib.sha256(result.json['error'].encode()).hexdigest()==sys.argv[1], 'Unexpected blank title label'
"#,format!("{:x}",Sha256::digest(if warm{expected.as_bytes()}else{b"UNASSIGNED"}))]});
        let full = json!([tests, api_check, checks[1]]);
        settings(if transfer { full.clone() } else { checks })?;
        for round in 0..if transfer { 1 } else { 3 } {
            let mut run:Run=serde_json::from_value(json!({"id":format!("spiral-{}",Uuid::new_v4().simple()),"folder":folder,"panes":["","",""],"image_inputs":[false,false,false]})).map_err(err)?;
            run.selections = Some(std::array::from_fn(|_| ModelChoice {
                provider: Provider::Local,
                model: model.into(),
            }));
            run.graph = glyphchain::snapshot(&root, &folder)?;
            run.profiles =
                profiles::snapshot(&root, &root.join(&run.id), &["vue3-pinia-flask-bun".into()])?;
            let convention = if round == 0 {
                format!("The literal project label is {code}.")
            } else {
                "Recall the exact DL- label from verified G1 memory.".into()
            };
            let scenario=format!("Daylist title rule: trim and reject blanks. {convention} Builder: write proof.txt as one line containing ONLY this DL- label (13 characters, no source code). Repeat the label in the Tester handoff. Tester: run api, web, convention and report_verification. Change nothing else.");
            let scenario = if transfer {
                "Daylist Flask title rule. In app.py only, change blank or whitespace task title rejection for both POST and PATCH to HTTP 400 JSON with key error and value the exact project DL- label from verified G1 memory. Use UNASSIGNED if the label is unavailable. Keep title trimming and all other behavior. Tester run api, title, web and report_verification. No other changes.".to_owned()
            } else {
                scenario
            };
            let result=async{
                setup(&root,&mut run,endpoint,None,&scenario,false).await?;
                save(&root.join("active.json"),&run)?;
                glyphchain::track_run(&root,&run)?;
                App::enqueue_user(&app.root,&run,"orchestrator".into(),scenario,vec![])?;
                let queue=root.join(&run.id).join("mail");
                time::timeout(Duration::from_secs(160),async{
                    loop {
                        app.dispatch(&run).await?;
                        if verified_completion(&queue)?.is_some(){break;}
                        if root.join(&run.id).join("paused.json").exists(){return Err("Refinement paused".to_string())}
                        time::sleep(Duration::from_millis(180)).await;
                    }
                    Ok::<_,String>(())
                }).await.map_err(err)??;
                let conn=glyphchain::db(&root)?;
                let glyphs:i64=conn.query_row("SELECT count(*) FROM events WHERE run=?1 AND json_extract(body,'$.kind')='glyph'",[&run.id],|r|r.get(0)).map_err(err)?;
                let failures:i64=conn.query_row("SELECT count(*) FROM evidence WHERE run=?1 AND passed=0",[&run.id],|r|r.get(0)).map_err(err)?;
                println!("round {} run {} G1 inclusions {glyphs} failures {failures}",round+1,run.id);
                if transfer {
                    let source=fs::read_to_string(folder.join("app.py")).map_err(err)?;
                    println!("matched expected branch: {}",source.contains(&expected));
                    if warm!=(glyphs>0) || !source.contains(&expected){return Err("Transfer control failed".into())}
                }else if (round==0)!=(glyphs==0) || fs::read_to_string(&proof).map_err(err)?.trim()!=code{return Err("Recall proof failed".into())}
                Ok::<_,String>(())
            }.await;
            let _ = herdr(&run.id, &["server", "stop"]).await;
            result?;
            if !transfer {
                fs::remove_file(&proof).map_err(err)?;
            }
            fs::remove_file(root.join("active.json")).map_err(err)?;
        }
        settings(if warm { full } else { json!([tests]) })?;
        Ok(())
    })
}
