(function startPanel(){
  "use strict";
  const $=s=>document.querySelector(s), {esc,button,titles,views}=window.V;
  const ui={page:"status",picks:{},list:null,dirty:false,expanded:new Set(),measuredAt:"",busy:false};
  const modal=$("#modal"),view=$("#view");
  let s,refreshing=false,oldShape="",lastStatus="",toastTimer;
  const native=window.__TAURI__;
  const invoke=(cmd,args={})=>native.core.invoke(cmd,args);
  const action=(type,fields={})=>invoke("execute",{action:{type,...fields}});
  const errorText=e=>String(e?.message||e);
  function toast(message){clearTimeout(toastTimer);const box=$("#toast");box.textContent=message;box.hidden=false;toastTimer=setTimeout(()=>{box.hidden=true;},6500);}
  function dialog(title,content,yes="Готово",no="",danger=false){
    if(modal.open)modal.close("cancel");
    $("#modal-body").innerHTML=`<h2>${esc(title)}</h2>${content}`;
    $("#modal-actions").innerHTML=`${no?`<button formnovalidate value="cancel" class="btn">${esc(no)}</button>`:""}<button value="ok" class="btn ${danger?"danger":"primary"}">${esc(yes)}</button>`;
    modal.returnValue="cancel";
    return new Promise(resolve=>{modal.addEventListener("close",()=>resolve(modal.returnValue==="ok"),{once:true});modal.showModal();});
  }
  const confirm=(title,message,yes="Продолжить",danger=false)=>dialog(title,`<p>${esc(message)}</p>`,yes,"Отмена",danger);
  function header(){
    $("#page-title").textContent=titles[ui.page];
    const head=$("#head-action");
    head.innerHTML=ui.page==="status"?button("measure",s?.probing?"Проверяем…":"Проверить связь",{symbol:"refresh",disabled:!!s?.probing}):ui.page==="components"?button("versions","Проверить версии",{symbol:"refresh",disabled:!!s?.active}):"";
    document.querySelectorAll("nav button").forEach(b=>{b.classList.toggle("selected",b.dataset.page===ui.page);b.setAttribute("aria-label",titles[b.dataset.page]);b.title=titles[b.dataset.page];if(b.dataset.page===ui.page)b.setAttribute("aria-current","page");else b.removeAttribute("aria-current");});
  }
  function draw(){
    if(!s)return;
    const active=document.activeElement, focusId=view.contains(active)?active.dataset.action:"",focusComp=active?.dataset?.id;
    header();view.innerHTML=views[ui.page](s,ui);view.setAttribute("aria-busy","false");
    if(focusId){const el=[...view.querySelectorAll("[data-action]")].find(b=>b.dataset.action===focusId&&b.dataset.id===focusComp);el?.focus({preventScroll:true});}
  }
  function progress(){
    const job=s?.active||ui.busy;
    $("#progress").hidden=!job;$("#job-name").textContent=typeof job==="string"?job:"Выполнение операции…";$("#cancel").hidden=!/роверка профилей|Автопроверка/.test(s?.active||"");
  }
  async function refresh(force=false){
    if(refreshing&&!force)return;
    const ticket=++refresh.serial;refreshing=true;
    try{
      const data=await invoke("snapshot");if(ticket!==refresh.serial)return;
      for(const c of data.components){if(ui.picks[c.id]&&!c.options.includes(ui.picks[c.id]))delete ui.picks[c.id];}
      const shape=JSON.stringify([data.components,data.settings,data.updates,data.admin]);
      const status=JSON.stringify([data.readings,data.probing,data.journal.slice(-4),data.active,shape]);
      const readingsChanged=s&&JSON.stringify(data.readings)!==JSON.stringify(s.readings);
      if(readingsChanged&&data.readings.length)ui.measuredAt=new Date().toLocaleTimeString("ru-RU",{hour:"2-digit",minute:"2-digit"});
      s=data;progress();
      if(force||!oldShape||(ui.page==="status"&&status!==lastStatus)||(ui.page!=="filters"&&shape!==oldShape)||(ui.page==="components"&&s.active!==refresh.previousJob))draw();
      oldShape=shape;lastStatus=status;refresh.previousJob=s.active;
    }finally{if(ticket===refresh.serial)refreshing=false;}
  }
  refresh.serial=0;
  async function go(page){
    if(!Object.hasOwn(titles,page))return;
    if((ui.dirty||ui.portDraft)&&!(await confirm("Покинуть редактор?","Несохранённые изменения будут потеряны.","Перейти")))return;
    ui.dirty=false;ui.portDraft=null;ui.list=null;ui.page=page;$("main").scrollTop=0;draw();
    if(page==="filters"&&s.components[0].installed)await openList(s.lists[0]);
  }
  async function openList(name){
    const serial=++openList.serial;
    const edit=await action("read_list",{name});
    if(serial!==openList.serial || ui.page!=="filters")return;
    ui.list=edit;ui.dirty=false;draw();
  }
  openList.serial=0;
  async function measure(){
    try{if(s?.probing)return;s.probing=true;draw();await invoke("measure");ui.measuredAt=new Date().toLocaleTimeString("ru-RU",{hour:"2-digit",minute:"2-digit"});}
    finally{await refresh(true);}
  }
  async function work(label,fn,notice){
    if(ui.busy){toast("Дождись завершения текущей операции.");return;}
    ui.busy=label;progress();
    try{const result=await fn();if(notice)toast(typeof notice==="function"?notice(result):notice);return result;}
    finally{ui.busy=false;await refresh(true);}
  }
  async function handle(type,id,value){
    const c=s.components.find(x=>x.id===id), component={component:id};
    switch(type){
      case "navigate":return go(value);
      case "measure":return measure();
      case "journal":return dialog("Журнал операций",window.V.logs(s.journal,100),"Закрыть");
      case "folder":return action("folder",{which:value});
      case "versions":{
        const result=await work("Проверка версий",()=>action("check_versions"));
        if(result)await dialog("Версии Flowseal",`<p>${esc(result.join("\n"))}</p>`);return;
      }
      case "install":return work("Загрузка "+c.name,()=>action("install",component),c.name+" готов к работе");
      case "import":
        if(await confirm("Импортировать "+c.name+"?","Панель скопирует файлы, конфигурацию и списки из 2.x в выбранную папку 3.0.","Импортировать"))
          return work("Импорт "+c.name,()=>action("import",component),"Копия готова");return;
      case "remove":
        if(await confirm("Удалить "+c.name+"?","Будут удалены файлы и настройки этого компонента из установки 3.0.","Удалить",true))
          return work("Удаление "+c.name,()=>action("remove",component),"Компонент удалён");return;
      case "apply": case "test": case "auto":{
        if(id==="zapret"&&!s.admin){
          if(await confirm("Нужны права администратора","Windows запросит разрешение на запуск панели. Затем выбери действие ещё раз.","Перезапустить"))await action("elevate");return;
        }
        if(type==="apply"){const name=ui.picks[id]||c.selected;return work("Запуск "+c.name,()=>action("apply",{...component,name}),"Профиль применён");}
        if(await confirm("Проверить профили?","Панель поочерёдно переключит профили. Связь может кратко прерываться. "+(type==="auto"?"После теста будет запущен лучший профиль.":"После теста будет восстановлено исходное состояние."),"Начать")){
          const winner=await work("Проверка профилей",()=>action("test",{...component,apply:type==="auto"}),v=>"Лучший профиль · "+v);
          if(winner){ui.picks[id]=winner;draw();}
        }return;
      }
      case "stop":return work("Остановка "+c.name,()=>action("stop",component),"Компонент остановлен");
      case "diagnose":{
        const rows=await work("Диагностика",()=>action("diagnose"));
        if(rows)await dialog("Диагностика Windows",`<pre>${esc(rows.join("\n"))}</pre>`);return;
      }
      case "hosts":case "timestamps":
        if(await confirm(type==="hosts"?"Обновить системный hosts?":"Включить TCP timestamps?",type==="hosts"?"Будет обновлён блок адресов Flowseal. Копия исходного hosts сохранится в zapretGUI-data\\backups.":"Параметр TCP будет изменён для всей Windows.","Применить"))
          return work("Изменение параметра Windows",()=>action(type),"Готово");return;
      case "readList":
        if(ui.dirty&&!(await confirm("Перечитать файл?","Правки в редакторе будут заменены содержимым файла.","Перечитать")))return;
        return openList($("#list-name").value);
      case "saveList":{
        if(!ui.list)return;const {name,token}=ui.list,text=$("#list-content").value;
        await action("save_list",{name,token,text});await openList(name);toast("Список сохранён");return;
      }
      case "filters":{
        if(ui.dirty&&!(await confirm("Применить фильтры?","Редактор перечитает список с диска.","Применить")))return;
        const ports={mode:$("#port-mode").value,tcp:$("#tcp").value.trim(),udp:$("#udp").value.trim()},mode=$("#ip-mode").value;
        await work("Применение фильтров",()=>action("filters",{ports,mode}),"Фильтры применены");ui.portDraft=null;await openList(ui.list?.name||s.lists[0]);return;
      }
      case "ips":
        if(await confirm("Обновить IPSet?","Панель загрузит список Flowseal и сохранит предыдущую версию рядом с файлом.","Обновить")){
          await work("Обновление IPSet",()=>action("update_ips"));await openList("ipset-all.txt");toast("IPSet обновлён");}return;
      case "sample":{
        const game=$("#sample-type").value==="game",name=$("#sample-name").value;
        return work("Замена шаблона",()=>action("sample",{game,name}),"Шаблон применён");
      }
      case "connect":return action("open_telegram");
      case "copyLink":{
        const link=await action("telegram_link");
        try{await navigator.clipboard.writeText(link);toast("Ссылка скопирована");}
        catch{await dialog("Ссылка для Telegram",`<input readonly value="${esc(link)}" aria-label="Ссылка для Telegram">`);}return;
      }
      case "proxy":{
        const p=await action("read_proxy");
        if(await dialog("Порт и ключ прокси",`<div class="stack"><label>Локальный порт<input id="proxy-port" type="number" min="1" max="65535" required value="${esc(p.port)}"></label><label>Ключ MTProto<input id="proxy-key" type="password" maxlength="32" pattern="[0-9a-fA-F]{32}" required value="${esc(p.secret)}"></label></div>`,"Сохранить","Отмена")){
          const port=Number($("#proxy-port").value),secret=$("#proxy-key").value.trim();
          await work("Сохранение прокси",()=>action("save_proxy",{port,secret}),"Настройки прокси сохранены");
        }return;
      }
      case "panelUpdate":{
        const info=await work("Проверка версии панели",()=>action("panel_update"));
        if(!info){toast("Для версии 3.0.0 обновлений нет");return;}
        if(await confirm("Доступна версия "+info.version,info.changes,"Установить"))await work("Загрузка установщика",()=>action("install_panel",{version:info.version}));
        return;
      }
      case "elevate":return action("elevate");
      case "quit":if(await confirm("Выйти из zapretGUI?","Панель остановит компоненты, которые запустила сама.","Выйти"))await action("quit");return;
    }
  }
  function safely(fn){return Promise.resolve().then(fn).catch(e=>toast(errorText(e)));}
  document.addEventListener("click",event=>{
    const b=event.target.closest("button");if(!b||b.disabled)return;
    if(b.dataset.chrome)return safely(()=>invoke("chrome",{button:b.dataset.chrome}));
    if(b.id==="cancel")return safely(()=>invoke("cancel"));
    if(!s)return;
    if(b.dataset.page)return safely(()=>go(b.dataset.page));
    if(b.dataset.action)return safely(()=>handle(b.dataset.action,b.dataset.id,b.dataset.value));
  });
  document.addEventListener("change",event=>{
    const el=event.target;
    if(el.dataset.pick)ui.picks[el.dataset.pick]=el.value;
    if(el.dataset.setting){
      const key=el.dataset.setting,enabled=el.checked;el.disabled=true;
      safely(async()=>{try{await action("setting",{key,enabled});}finally{await refresh(true);}});
    }
    if(el.id==="list-name")safely(async()=>{
      if(ui.dirty&&!(await confirm("Сменить файл?","Несохранённые правки будут потеряны.","Сменить"))){el.value=ui.list.name;return;}
      await openList(el.value);
    });
  });
  document.addEventListener("input",event=>{
    if(event.target.id==="list-content"&&ui.list){ui.dirty=true;ui.list.text=event.target.value;}
    if(["tcp","udp","port-mode","ip-mode"].includes(event.target.id)){
      ui.portDraft={mode:$("#port-mode").value,tcp:$("#tcp").value,udp:$("#udp").value,ipMode:$("#ip-mode").value};
    }
  });
  document.addEventListener("toggle",e=>{const key=e.target.dataset?.service;if(key){if(e.target.open)ui.expanded.add(key);else ui.expanded.delete(key);}},true);
  modal.addEventListener("click",e=>{if(e.target===modal)modal.close("cancel");});
  async function boot(){
    if(!native)throw Error("Открой zapretGUI.exe из папки установки.");
    await refresh(true);
    await native.event.listen("navigate",e=>safely(()=>go(e.payload)));
    await native.event.listen("refresh",()=>safely(()=>refresh()));
    await native.event.listen("notice",e=>toast(e.payload));
    setInterval(()=>{if(!document.hidden)safely(()=>refresh());},2500);
    document.addEventListener("visibilitychange",()=>{if(!document.hidden)safely(()=>refresh());});
  }
  boot().catch(e=>{view.innerHTML=`<div class="panel"><h2>Не удалось открыть панель</h2><p>${esc(errorText(e))}</p></div>`;});
})();
