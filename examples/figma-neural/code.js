// Local, offline draft generator. All text remains editable.
async function design() {
  for (const style of ["Regular","Medium","Semi Bold","Bold"]) await figma.loadFontAsync({family:"Inter",style});
  const page = figma.currentPage, f = figma.createFrame();
  f.name="Neural / Desktop 1440"; f.resize(1440,1560); f.clipsContent=true;
  f.x=page.children.reduce((x,c)=>c===f?x:Math.max(x,c.x+c.width+100),0);
  const ink="F5F6FF", sub="A7AAC0", accent="B2ACFF", bg="090B12", line="282B3D", cyan="71E7D8", orange="FCAB80";
  function fill(hex,a=1) {return [{type:"SOLID",color:{r:parseInt(hex.slice(0,2),16)/255,g:parseInt(hex.slice(2,4),16)/255,b:parseInt(hex.slice(4),16)/255},opacity:a}]}
  f.fills=fill(bg);
  function node(n,name,x,y,c) {f.appendChild(n);n.name=name;n.x=x;n.y=y;n.fills=fill(c);return n}
  function box(name,x,y,w,h,c,r=0,stroke) {let n=node(figma.createRectangle(),name,x,y,c);n.resize(w,h);n.cornerRadius=r;if(stroke)n.strokes=fill(stroke);return n}
  function txt(s,x,y,size,color=ink,style="Regular",tracking=0) {let n=node(figma.createText(),s,x,y,color);n.fontName={family:"Inter",style};n.fontSize=size;n.letterSpacing={value:tracking,unit:"PERCENT"};n.characters=s;return n}
  function dot(x,y,c,r=5) {let n=node(figma.createEllipse(),"Status",x-r,y-r,c);n.resize(2*r,2*r);return n}
  function button(x,y,w,label,primary=false) {box(label,x,y,w,48,primary?accent:"141621",10,primary?null:line);let n=txt(label,x,y+14,16,primary?bg:ink,"Semi Bold");n.x=x+(w-n.width)/2}
  function divider(x,y,w){box("Divider",x,y,w,1,line)}
  function wave(d,c,opacity,width) {
    const path=figma.createNodeFromSvg('<svg width="1440" height="640" xmlns="http://www.w3.org/2000/svg"><path d="'+d+'" fill="none" stroke="#'+c+'" stroke-width="'+width+'"/></svg>');
    f.appendChild(path);path.x=0;path.y=70;path.name="Signal";path.opacity=opacity;
  }
  for(let i=0;i<54;i++){
    const t=i/53;
    wave("M 610 "+(442-120*t)+" C 820 "+(660-380*t)+" 840 "+(10+330*t)+" 1070 "+(285+40*t)+" S 1320 "+(10+400*t)+" 1480 "+(108+190*t),i<20?cyan:i<38?"8F97FF":"C079FF",0.15+0.27*Math.pow(Math.cos(i*.22),6),1);
  }
  for(const a of [[883,373,cyan,"Agy"],[1075,377,accent,"Codex"],[1320,273,orange,"Claude"]]){
    const [x,y,c,label]=a;
    dot(x,y,c,30).opacity=.08;dot(x,y,c,15).opacity=.21;dot(x,y,c,6);
    txt(label,x-18,y-48,15,ink,"Medium");
  }
  txt("N",92,26,32,accent,"Bold",-9);txt("Neural",131,30,24,ink,"Semi Bold",-4);
  txt("Produto",530,38,15,sub);txt("Como funciona",650,38,15,sub);txt("Documentação",823,38,15,sub);
  button(1170,22,178,"Baixar Neural  ↓");divider(92,92,1256);
  dot(101,196,cyan,4);txt("NEURAL PARA WINDOWS",116,188,13,cyan,"Semi Bold",9);
  txt("Três IAs.",92,226,84,ink,"Semi Bold",-6);
  txt("Um só projeto.",92,313,84,accent,"Semi Bold",-6);
  txt("Coordene Agy, Claude e Codex no seu computador.",96,448,21,sub);
  txt("Acompanhe cada comando e revise as mudanças.",96,480,21,sub);
  button(96,560,226,"Baixar para Windows  ↓",true);button(338,560,192,"Ver como funciona");
  box("Neural desktop",92,706,1256,514,"10121B",20,"32354A");
  txt("N    Neural",122,730,18,ink,"Semi Bold");txt("Projetos   /   Atlas",345,732,15,sub);
  dot(1210,742,cyan,4);txt("Core local",1224,732,15,sub);
  divider(92,775,1256);box("Sidebar",346,776,1,443,line);box("Inspector",1002,776,1,443,line);
  txt("+   Nova conversa",120,813,16,ink,"Medium");txt("PROJETOS",120,886,12,sub,"Semi Bold",8);
  box("Selected",108,916,220,44,"212339",8);txt("Atlas",126,927,16,accent,"Medium");
  txt("Terminal & MCP",124,995,16,sub);txt("Brain",124,1036,16,sub);
  txt("Distribuição de tarefas",386,812,23,ink,"Semi Bold",-3);
  txt("Crie a página de cadastro e valide o formulário.",386,866,17,sub);
  const agents=[["Agy","Mapeou os componentes",cyan],["Codex","Implementou o formulário",accent],["Claude","Revisou os testes",orange]];
  agents.forEach(([name,msg,c],i)=>{const y=937+i*56;dot(396,y,c);txt(name,415,y-11,16,c,"Semi Bold");txt(msg,532,y-11,16,ink);txt("✓",942,y-11,16,cyan)});
  box("Composer",384,1110,580,72,"181B28",13,line);txt("Envie uma mensagem…",405,1135,16,sub);dot(929,1146,accent,17);txt("↑",922,1133,19,bg,"Bold");
  txt("Saldo dos planos",1034,815,19,ink,"Semi Bold");
  agents.forEach(([name,msg,c],i)=>{const y=902+i*80;txt(name,1034,y,16,ink);txt([82,65,74][i]+"%",1265,y,16,c);box("Track",1034,y+32,275,5,line,2);box("Balance",1034,y+32,[225,178,203][i],5,c,2)});
  txt("Dados ilustrativos",1034,1160,13,sub);
  txt("Do pedido à revisão.",92,1314,44,ink,"Semi Bold",-5);
  txt("Conecte suas contas, escolha a pasta e acompanhe o trabalho das três IAs.",94,1384,19,sub);
  button(1108,1340,240,"Baixar para Windows  ↓",true);divider(92,1480,1256);
  txt("Neural",92,1504,16,accent,"Semi Bold");txt("Documentação     ·     GitHub",1112,1504,15,sub);
  page.selection=[f];figma.viewport.scrollAndZoomIntoView([f]);figma.closePlugin("Neural · Website");
}
design().catch(e=>figma.closePlugin(String(e)));
