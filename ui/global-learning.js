(() => {
  const el = id => document.getElementById("global-" + id);
  const dialog = document.getElementById("global-learning");
  const node = (tag, text) => {
    const n = document.createElement(tag);
    n.textContent = text;
    return n;
  };
  let data, limit = 30, target, busy = false;
  let generation = 0;
  window.addEventListener("spiral-memory-cleared", () => {
    generation++;
    data = target = null;
    limit = 30;
    el("content").hidden = true;
    el("search").value = el("state").value = "";
    for (const id of ["project","lessons","days","answer","source","counts","matches","status"]) el(id)?.replaceChildren();
  });
  function filter() {
    if (!data) return;
    const text = el("search").value.toLowerCase().trim();
    const rows = data.lessons.filter(item =>
      (!el("project").value || item.project === el("project").value) &&
      (!el("state").value || item.state === el("state").value) &&
      [item.profile, item.problem, item.approach].join(" ").toLowerCase().includes(text));
    el("matches").textContent = rows.length ? "Showing " + Math.min(rows.length,limit) + " of " + rows.length : "No matching lessons.";
    el("more").hidden = rows.length <= limit;
    el("lessons").replaceChildren(...rows.slice(0,limit).map(item => {
      const entry = document.createElement("details");
      const summary = document.createElement("summary");
      summary.append(node("small", [item.project,item.profile || "General",item.state,item.shared ? "Shared" : "Private"].join(" · ")),
        node("span",item.problem));
      entry.append(summary, node("p",item.approach),
        node("small",new Date(item.updated).toLocaleString()+" · "+item.tasks+" verified tasks · "+item.checks+" linked checks · "+item.after_recall+" verified after recall"),
        node("p",[item.scope || "Project only",item.passed && "Passed "+item.passed.split(",").join(", ")].filter(Boolean).join(" · ")),node("code",item.glyph));
      return entry;
    }));
  }
  async function refresh() {
    el("status").textContent = "Reading the local graph…";
    el("content").hidden = true;
    try {
      const epoch = generation;
      const snapshot = await invoke("global_learning");
      if (epoch !== generation) return;
      data = snapshot;
      const verified = data.lessons.filter(row=>row.state==="verified").length;
      const total = name => data.days.reduce((sum, day)=>sum+day[name],0);
      el("counts").replaceChildren(...[[data.projects,"Projects"],[verified,"Verified lessons"],
        [total("recalled"),"Recall events"],[total("glyphs"),"G1 blocks"]].map(([count,label])=>{
          const stat=document.createElement("div");
          stat.append(node("strong",count),node("span",label));
          return stat;
        }));
      el("status").textContent = "All projects on this device · "+(data.lessons.length-verified)+" excluded lessons · "+data.observations+" historical reports";
      el("answer").textContent = data.summary?.answer || (verified ? "Generate a summary of the current evidence." : "Verify a task to create your first lesson.");
      el("source").textContent = data.summary ? data.summary.model+" · "+new Date(data.summary.created).toLocaleString()+" · AI interpretation, check the evidence below." : "";
      const model=config.selections.find(choice=>choice.provider==="local")?.model;
      target = model && config.endpoint ? {model,endpoint:config.endpoint,revision:data.revision} : null;
      el("generate").disabled = !target || !verified;
      el("disclosure").textContent = target ?
        "Send redacted problem and approach excerpts from all verified lessons, including private projects, plus recall status and check IDs to "+model+" at "+config.endpoint+". Sensitive text may remain. The summary stays on this device and is never sent to agents." :
        "Choose a local agent model in Models to generate a summary.";
      el("days").replaceChildren(...data.days.map(day=>{
        const tr = document.createElement("tr");
        for (const key of ["day","verified","recalled","glyphs","repairs","checks"]) tr.append(node("td",day[key]));
        return tr;
      }));
      el("history").hidden=!data.days.length;
      const selected=el("project").value;
      const names=[...new Set(data.lessons.map(row=>row.project))].sort();
      el("project").replaceChildren(new Option("All projects",""),...names.map(n=>new Option(n,n)));
      if(names.includes(selected))el("project").value=selected;
      filter();
      el("content").hidden=false;
    } catch(e){el("status").textContent=String(e)}
  }
  for (const name of ["project","state","search"]) el(name).addEventListener("input",()=>{limit=30;filter()});
  el("more").onclick=()=>{limit+=30;filter()};
  el("refresh").onclick=refresh;
  document.getElementById("open-global").onclick=()=>{dialog.showModal();if(!busy)void refresh()};
  el("generate").onclick=async()=>{
    if(busy||!target)return;
    busy=true;
    el("generate").disabled=el("refresh").disabled=true;
    el("status").textContent="Summarizing verified lessons…";
    try {await invoke("summarize_learning",target);await refresh()}
    catch(e){el("status").textContent=String(e);el("generate").disabled=false}
    finally{busy=false;el("refresh").disabled=false}
  };
})();
