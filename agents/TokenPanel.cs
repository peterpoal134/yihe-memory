// Windows desktop monitor. The adapter writes numbers only. No web listener.
using System;
using System.IO;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Collections.Generic;
using System.Windows.Forms;
using System.Web.Script.Serialization;
using System.Globalization;
using System.Text;

public sealed class TurnData {
    public long time {get;set;}
    public int toolMode,compat,toolsBefore,toolsSent,masked,guard;
    public int turn,steps,before,after,budget,mem,summary,kept,omitted,removed,toolClips,overflow,skipped,input,output,cached,measured,unknown,fault;
    public bool Reported {get{return steps>0 && measured==steps && unknown==0;}}
}
public sealed class Ledger { public TurnData[] records {get;set;} }
public sealed class TokenPanel : Form {
    const string folder="YiheGeneralAdapter";
    const string edition="通用版";
    const string ink="#152E40", muted="#506879", soft="#DFE8EB", teal="#007862", blue="#5979C9", orange="#A74A20";
    readonly string root=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),folder);
    readonly JavaScriptSerializer json=new JavaScriptSerializer();
    readonly Timer timer=new Timer();
    readonly string[] keys={"budget","turns","memory","summary","tool"};
    readonly string[] names={"单次输入预算","保留对话轮数","本轮记忆","历史摘录","单条工具结果"};
    readonly int[] min={2048,1,128,0,128}, max={65536,20,4096,3072,8192}, initial={8192,6,1200,720,960};
    readonly RadioButton[] choices=new RadioButton[3];
    int selectedMode;
    void Choose(int index){
        selectedMode=index;
        for(int i=0;i<3;i++){
            choices[i].Checked=i==index;
            choices[i].BackColor=C(i==index?teal:"#EAF2F3");
            choices[i].ForeColor=C(i==index?"#FFFFFF":ink);
            choices[i].FlatAppearance.CheckedBackColor=C(teal);
        }
        canvas.Invalidate();
    }
    readonly string[] modeNames={"智能模式","聊天模式","完整模式"};
    readonly string[] modeNotes={"自动选用工具，复杂任务保留完整能力。","精简工具，保留已授权的对话记忆。","使用 DSH 原有工具与权限。"};
    readonly NumericUpDown[] fields=new NumericUpDown[5];
    TurnData[] rows=new TurnData[0];
    string notice="", error="";
    float scale;
    int offset=0;
    long stamp=-1;
    readonly Panel canvas=new Surface();
    sealed class Surface:Panel {public Surface(){DoubleBuffered=true;}}
    static Color C(string s){return ColorTranslator.FromHtml(s);}
    static string F(int n){return n.ToString("N0",CultureInfo.InvariantCulture);}
    static string Clock(long n){
        if(n<0||n>253402300799000L)return "—";
        return new DateTime(1970,1,1,0,0,0,DateTimeKind.Utc).AddMilliseconds(n).ToLocalTime().ToString("HH:mm:ss");
    }
    static string Saving(TurnData t){
        return t.before<1?"—":(Math.Max(0,1.0-t.after/(double)t.before)*100).ToString("0.0",CultureInfo.InvariantCulture)+"%";
    }
    int P(int x){return (int)Math.Round(x*scale);}
    Rectangle R(int x,int y,int w,int h){return new Rectangle(P(x),P(y),P(w),P(h));}
    void TextAt(Graphics g,string s,int x,int y,int size,string color,bool bold=false){
        using(var font=new Font("Microsoft YaHei UI",Math.Max(10,size*scale),bold?FontStyle.Bold:FontStyle.Regular,GraphicsUnit.Pixel))
            TextRenderer.DrawText(g,s,font,new Point(P(x),P(y)),C(color),TextFormatFlags.NoPadding|TextFormatFlags.NoPrefix);
    }
    void Card(Graphics g,int x,int y,int w,int h,string fill="#FFFFFF"){
        Rectangle b=R(x,y,w,h);
        int r=P(20);
        using(var path=new GraphicsPath()){
            path.AddArc(b.Left,b.Top,r,r,180,90);
            path.AddArc(b.Right-r,b.Top,r,r,270,90);
            path.AddArc(b.Right-r,b.Bottom-r,r,r,0,90);
            path.AddArc(b.Left,b.Bottom-r,r,r,90,90);
            path.CloseFigure();
            using(var brush=new SolidBrush(C(fill))) g.FillPath(brush,path);
            using(var pen=new Pen(C(soft))) g.DrawPath(pen,path);
        }
    }
    void Line(Graphics g,string color,int x,int y,int end,int to,int thickness=1){
        using(var p=new Pen(C(color),Math.Max(1,P(thickness))))g.DrawLine(p,P(x),P(y),P(end),P(to));
    }
    void AddButton(string name,int x,int y,int w,int h,bool main,EventHandler fn){
        var b=new Button{Text=name,Bounds=R(x,y,w,h),FlatStyle=FlatStyle.Flat,BackColor=C(main?teal:"#EAF2F3"),
            ForeColor=main?Color.White:C(ink),Cursor=Cursors.Hand,Font=new Font("Microsoft YaHei UI",14*scale,FontStyle.Bold,GraphicsUnit.Pixel)};
        b.FlatAppearance.BorderSize=0;b.Click+=fn;canvas.Controls.Add(b);
    }
    void ChangePage(int delta){offset=Math.Min(Math.Max(0,rows.Length-6),Math.Max(0,offset+delta));canvas.Invalidate();}
    string FileAt(string leaf){return Path.Combine(root,leaf);}
    string Read(string leaf){
        using(var stream=new FileStream(FileAt(leaf),FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete)){
            if(stream.Length>262144)throw new IOException();
            using(var reader=new StreamReader(stream))return reader.ReadToEnd();
        }
    }
    void UpdateRows(){
        try{
            string name=FileAt("context-usage.json");
            if(!File.Exists(name)){rows=new TurnData[0];stamp=-1;return;}
            long m=File.GetLastWriteTimeUtc(name).Ticks;
            if(stamp!=m){
                var data=json.Deserialize<Ledger>(Read("context-usage.json"));
                if(data==null||data.records==null||data.records.Length>180||Array.IndexOf(data.records,null)>=0)throw new IOException();
                rows=data.records;stamp=m;offset=Math.Min(offset,Math.Max(0,rows.Length-6));
            }
            error="";
        }catch{error="读取中，稍后刷新";}
        canvas.Invalidate();
    }
    void Save(object sender,EventArgs e){
        try{
            Directory.CreateDirectory(root);
            var cfg=new Dictionary<string,int>();
            cfg["toolMode"]=selectedMode;
            for(int i=0;i<keys.Length;i++)cfg[keys[i]]=(int)fields[i].Value;
            var dest=FileAt("context-policy.json");
            var tmp=dest+"."+Guid.NewGuid().ToString("N")+".tmp";
            File.WriteAllText(tmp,json.Serialize(cfg),new UTF8Encoding(false));
            if(File.Exists(dest))File.Replace(tmp,dest,null);else File.Move(tmp,dest);
            notice="已保存，下轮对话生效";
        }catch{notice="未保存，请检查目录权限";}
        canvas.Invalidate();
    }
    public TokenPanel(){
        Text="忆核用量  ·  "+edition;
        AutoScaleMode=AutoScaleMode.None;
        var screen=Screen.PrimaryScreen.WorkingArea;
        using(var g=CreateGraphics())scale=(float)Math.Max(.75,Math.Min(g.DpiX/96.0,Math.Min((screen.Width-42)/1064.0,(screen.Height-62)/782.0)));
        ClientSize=new Size(P(1064),P(782));StartPosition=FormStartPosition.CenterScreen;
        FormBorderStyle=FormBorderStyle.FixedSingle;MaximizeBox=false;
        BackColor=C("#F1F5F7");canvas.Dock=DockStyle.Fill;canvas.Paint+=Draw;Controls.Add(canvas);
        Dictionary<string,int> cfg=null;
        if(File.Exists(FileAt("context-policy.json")))try{cfg=json.Deserialize<Dictionary<string,int>>(Read("context-policy.json"));}catch{notice="设置损坏，显示默认值";}
        for(int i=0;i<3;i++){
            int index=i;
            var btn=new RadioButton{Appearance=Appearance.Button,Bounds=R(766+i*84,237,79,34),
                FlatStyle=FlatStyle.Flat,TextAlign=ContentAlignment.MiddleCenter,Text=modeNames[i],
                AccessibleName=modeNames[i],Cursor=Cursors.Hand,Font=new Font("Microsoft YaHei UI",14*scale,FontStyle.Bold,GraphicsUnit.Pixel)};
            btn.FlatAppearance.BorderSize=0;
            choices[i]=btn;canvas.Controls.Add(btn);
            btn.CheckedChanged+=delegate{if(btn.Checked && index!=selectedMode){notice="修改后请应用设置";Choose(index);}};
        }
        Choose(cfg!=null&&cfg.ContainsKey("toolMode")&&cfg["toolMode"]>=0&&cfg["toolMode"]<3?cfg["toolMode"]:0);
        for(int i=0;i<5;i++){
            int v=initial[i];
            if(cfg!=null&&cfg.ContainsKey(keys[i])&&cfg[keys[i]]>=min[i]&&cfg[keys[i]]<=max[i])v=cfg[keys[i]];
            var f=new NumericUpDown{Minimum=min[i],Maximum=max[i],Value=v,Increment=i==1?1:i==0?512:64,ThousandsSeparator=true,TextAlign=HorizontalAlignment.Right,
                BorderStyle=BorderStyle.FixedSingle,Font=new Font("Microsoft YaHei UI",16*scale,FontStyle.Regular,GraphicsUnit.Pixel),AccessibleName=names[i]};
            f.Bounds=R(901,354+45*i,112,32);f.ValueChanged+=delegate{notice="修改后请应用设置";canvas.Invalidate();};
            fields[i]=f;canvas.Controls.Add(f);
        }
        AddButton("应用设置",766,613,139,38,true,Save);
        AddButton("恢复默认",914,613,99,38,false,delegate{Choose(0);for(int i=0;i<5;i++)fields[i].Value=initial[i];Save(null,null);});
        AddButton("更早",546,411,56,26,false,delegate{ChangePage(6);});
        AddButton("较新",608,411,56,26,false,delegate{ChangePage(-6);});
        AddButton("最新",670,411,48,26,false,delegate{ChangePage(-180);});
        UpdateRows();timer.Interval=1050;timer.Tick+=delegate{UpdateRows();};timer.Start();
        FormClosed+=delegate{timer.Dispose();};
    }
    void Graph(Graphics g,int last){
        Card(g,24,194,708,193);
        TextAt(g,"输入趋势",43,208,17,ink,true);
        TextAt(g,"最近 30 轮  ·  估算",135,212,12,muted);
        Line(g,blue,492,222,515,222,3); TextAt(g,"裁剪前",522,211,13,muted);
        Line(g,teal,609,222,632,222,3); TextAt(g,"发送前",639,211,13,muted);
        if(last<0){
            TextAt(g,"等待首轮对话",305,271,19,ink,true);
            TextAt(g,"启用适配器后，在 DSH 主会话中完成一轮对话。",209,310,14,muted);
            return;
        }
        int start=Math.Max(0,last-29), peak=100;
        for(int i=start;i<=last;i++)peak=Math.Max(peak,Math.Max(rows[i].before,rows[i].after));
        for(int i=0;i<3;i++){
            int y=251+50*i;
            Line(g,soft,115,y,703,y);
            TextAt(g,F(peak*(2-i)/2),43,y-9,12,muted);
        }
        for(int k=0;k<=1;k++) {
            int px=0,py=0;
            string col=k==0?blue:teal;
            using(var brush=new SolidBrush(C(col))){
                for(int i=start;i<=last;i++){
                    int x=115+(i-start)*588/Math.Max(1,last-start);
                    int y=351-(int)(100.0*(k==0?rows[i].before:rows[i].after)/peak);
                    if(i>start)Line(g,col,px,py,x,y,2);
                    if(i==last || last-start<8)g.FillEllipse(brush,R(x-3,y-3,6,6));
                    px=x;py=y;
                }
            }
        }
        TextAt(g,Clock(rows[start].time),115,358,12,muted);
        if(last>start)TextAt(g,Clock(rows[last].time),646,358,12,muted);
    }

    void Draw(object sender,PaintEventArgs e){
        var g=e.Graphics;
        g.SmoothingMode=SmoothingMode.AntiAlias;
        int last=rows.Length-1;
        var latest=last<0?new TurnData():rows[last];
        bool ok=last>=0 && latest.fault==0;
        string status=error!=""?error:last<0?"尚无数据":!ok?"未接管，请检查 DSH 版本":latest.overflow>0?"必需输入已超预算":latest.skipped>0?"本轮记忆未放入预算":"更新于 "+Clock(latest.time);
        TextAt(g,"忆核用量",26,15,26,ink,true);
        TextAt(g,"DSH    /    "+edition,164,26,14,muted);
        TextAt(g,status,825,25,14,ok&&latest.overflow==0?teal:orange,true);
        var labels=new[]{"裁剪前 · 估算","发送前 · 估算","节省输入 · 估算","模型回报 · 输入"};
        var vals=new[]{F(latest.before),F(latest.after),Saving(latest),latest.Reported?F(latest.input):"—"};
        var notes=new[]{"本轮 "+F(latest.steps)+" 次模型请求","记忆 "+F(latest.mem)+"   摘录 "+F(latest.summary),
            "减少 "+F(Math.Max(0,latest.before-latest.after))+" token", latest.Reported?"输出 "+F(latest.output)+"   缓存读取 "+F(latest.cached):"暂无完整用量回报"};
        for(int i=0;i<4;i++){
            int x=24+256*i;
            Card(g,x,64,248,116,i==2?"#E0F4EE":"#FFFFFF");
            TextAt(g,labels[i],x+18,76,14,muted,true);
            TextAt(g,ok?vals[i]:"—",x+18,98,28,i==2?teal:ink,true);
            TextAt(g,ok?notes[i]:"等待对话",x+18,146,13,muted);
        }
        Graph(g,last);
        Card(g,24,401,708,269);
        TextAt(g,"每轮记录",43,408,17,ink,true);
        TextAt(g,rows.Length==0?"按完成时间排列":String.Format("{0} – {1}  /  {2}",offset+1,Math.Min(rows.Length,offset+6),rows.Length),137,414,12,muted);
        int[] cols={43,127,187,267,345,411,485,553,640};
        string[] head={"时间","请求","裁剪前","发送前","记忆","摘录","节省","回报输入","回报输出"};
        for(int i=0;i<head.Length;i++)TextAt(g,head[i],cols[i],449,13,muted);
        if(last<0)TextAt(g,"仅记录时间与用量，不保存对话正文。",43,500,14,muted);
        for(int j=0;j<6 && last-offset-j>=0;j++){
            var r=rows[last-offset-j];
            int y=475+j*31;
            Line(g,soft,42,y-4,710,y-4);
            string[] v={Clock(r.time),F(r.steps),F(r.before),F(r.after),F(r.mem),F(r.summary),Saving(r),r.Reported?F(r.input):"—",r.Reported?F(r.output):"—"};
            for(int i=0;i<v.Length;i++)TextAt(g,r.fault!=0&&i>=2?"—":v[i],cols[i],y,13,i==6?teal:r.overflow>0&&i==3?orange:ink,i==6);
        }
        Card(g,746,194,294,550);
        TextAt(g,"工具模式",766,204,17,ink,true);
        TextAt(g,modeNotes[selectedMode],766,276,12,muted);
        Line(g,soft,766,301,1014,301);
        TextAt(g,"上下文预算",766,309,17,ink,true);
        TextAt(g,"单次请求 · 估算 token",871,313,12,muted);
        for(int i=0;i<5;i++)TextAt(g,names[i],766,348+45*i,14,ink);
        TextAt(g,"历史摘录设为 0 可关闭自动摘录。",766,578,13,muted);
        TextAt(g,notice,766,662,13,teal);
        Line(g,soft,766,689,1014,689);
        TextAt(g,"切换工具不修改已有授权。",766,698,13,muted);
        TextAt(g,"调整预算不删除原话或历史记录。",766,718,13,muted);
        Card(g,24,682,708,62);
        string lastMode=latest.toolMode>=0&&latest.toolMode<3?modeNames[latest.toolMode]:"未知";
        string compat=latest.compat==1?"检查兼容性，暂用原工具":latest.compat==2||!ok?"未筛选，请检查 DSH 兼容性":"接口正常";
        string toolState=latest.guard>0?"重复请求已停止":latest.masked!=0?"按模式筛选":"原工具集";
        TextAt(g,"上轮工具",43,701,16,ink,true);
        if(last>=0){
            TextAt(g,lastMode+"   ·   "+toolState,144,702,14,ink);
            TextAt(g,"注册 "+F(latest.toolsBefore)+"   /   发送 "+F(latest.toolsSent),361,702,14,ink);
            TextAt(g,compat,525,702,13,latest.compat==0&&ok?teal:orange,true);
        }else TextAt(g,"等 DSH 完成一轮对话后显示实际模式与兼容情况。",145,702,14,muted);
        TextAt(g,"每轮汇总全部请求。发送工具数取本轮单次最大值。模型回报包含缓存，实际费用以服务商账单为准。",26,753,12,muted);
    }
    [System.Runtime.InteropServices.DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    [STAThread] public static void Main(){
        SetProcessDPIAware();
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.Run(new TokenPanel());
    }
}
