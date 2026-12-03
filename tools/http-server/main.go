// linkslot-fileserver —— 极简 HTTP 文件服务器（单文件、无第三方依赖）
//
// 用途：以当前目录为根，把目录内容通过 HTTP 提供出去，默认监听 9090 端口。
// 双击运行即服务 exe 所在目录；也可用 -dir 指定目录、拖动文件夹到 exe 上。
package main

import (
	"bufio"
	"context"
	"errors"
	"flag"
	"fmt"
	"net"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"time"
)

const version = "1.0.0"

const (
	defaultPort = 9090
	// 读取请求头的超时；不设写超时，避免大文件下载被中断。
	readHeaderTimeout = 15 * time.Second
	idleTimeout       = 2 * time.Minute
)

func main() {
	var (
		dirFlag     = flag.String("dir", "", "服务根目录（默认：当前目录；双击运行时为 exe 所在目录）")
		portFlag    = flag.Int("port", defaultPort, "监听端口")
		hostFlag    = flag.String("host", "0.0.0.0", "监听地址，0.0.0.0 表示允许局域网访问，127.0.0.1 仅本机")
		openFlag    = flag.Bool("open", false, "启动后自动用浏览器打开首页")
		corsFlag    = flag.Bool("cors", false, "允许跨域访问（Access-Control-Allow-Origin: *）")
		quietFlag   = flag.Bool("q", false, "安静模式：不打印每个请求的访问日志")
		versionFlag = flag.Bool("version", false, "显示版本号")
	)
	flag.Usage = usage
	flag.Parse()

	if *versionFlag {
		fmt.Printf("linkslot-fileserver %s\n", version)
		return
	}

	root, err := resolveRoot(*dirFlag, flag.Args())
	if err != nil {
		fatal(err)
	}
	if *portFlag < 1 || *portFlag > 65535 {
		fatal(fmt.Errorf("端口无效：%d（有效范围 1-65535）", *portFlag))
	}

	handler := buildHandler(root, *corsFlag, *quietFlag)
	addr := net.JoinHostPort(*hostFlag, strconv.Itoa(*portFlag))

	ln, err := net.Listen("tcp", addr)
	if err != nil {
		fatal(fmt.Errorf("监听 %s 失败：%v\n提示：端口可能已被占用，可用 -port 换一个端口", addr, err))
	}

	srv := &http.Server{
		Handler:           handler,
		ReadHeaderTimeout: readHeaderTimeout,
		IdleTimeout:       idleTimeout,
	}

	printBanner(root, *hostFlag, *portFlag)
	if *openFlag {
		openBrowser(fmt.Sprintf("http://127.0.0.1:%d/", *portFlag))
	}

	stop := make(chan os.Signal, 1)
	signal.Notify(stop, os.Interrupt, syscall.SIGTERM)
	go func() {
		<-stop
		fmt.Println("\n正在停止服务器...")
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		_ = srv.Shutdown(ctx)
	}()

	if err := srv.Serve(ln); err != nil && !errors.Is(err, http.ErrServerClosed) {
		fatal(fmt.Errorf("服务器异常退出：%v", err))
	}
	fmt.Println("已停止。")
}

func usage() {
	fmt.Fprintf(os.Stderr, `linkslot-fileserver %s —— 把目录通过 HTTP 提供出去

用法：
  linkslot-fileserver [选项] [目录]

示例：
  linkslot-fileserver                       # 以当前目录为根，监听 9090
  linkslot-fileserver -dir D:\games         # 指定根目录
  linkslot-fileserver -port 8080 -open      # 换端口并打开浏览器
  linkslot-fileserver D:\games              # 目录也可以直接作为参数（支持把文件夹拖到 exe 上）

选项：
`, version)
	flag.PrintDefaults()
}

// resolveRoot 确定服务根目录：优先显式参数 / 位置参数，其次当前目录，最后 exe 目录。
func resolveRoot(dirFlag string, positional []string) (string, error) {
	cand := dirFlag
	if len(positional) > 0 {
		if cand != "" && !samePath(cand, positional[0]) {
			return "", fmt.Errorf("参数冲突：-dir %q 与位置参数 %q 同时给出", cand, positional[0])
		}
		cand = positional[0]
	}

	if cand == "" {
		wd, err := os.Getwd()
		switch {
		case err == nil && !isSystemDir(wd):
			cand = wd
		default:
			cand = exeDir()
		}
	}

	abs, err := filepath.Abs(cand)
	if err != nil {
		return "", fmt.Errorf("无法解析目录 %q：%v", cand, err)
	}
	abs = filepath.Clean(abs)

	info, err := os.Stat(abs)
	if err != nil {
		if os.IsNotExist(err) {
			return "", fmt.Errorf("目录不存在：%s", abs)
		}
		return "", fmt.Errorf("无法访问目录 %s：%v", abs, err)
	}
	if !info.IsDir() {
		return "", fmt.Errorf("不是目录：%s", abs)
	}
	return abs, nil
}

func samePath(a, b string) bool {
	aa, errA := filepath.Abs(a)
	bb, errB := filepath.Abs(b)
	if errA != nil || errB != nil {
		return false
	}
	return strings.EqualFold(filepath.Clean(aa), filepath.Clean(bb))
}

func exeDir() string {
	p, err := os.Executable()
	if err != nil {
		if wd, err2 := os.Getwd(); err2 == nil {
			return wd
		}
		return "."
	}
	return filepath.Dir(p)
}

// isSystemDir 判断当前目录是否属于「不像用户想要服务的目录」（如计划任务 / 快捷方式
// 把工作目录设成 System32 的情况），命中则回退到 exe 所在目录。
func isSystemDir(dir string) bool {
	clean := strings.TrimRight(filepath.Clean(strings.ToLower(dir)), `\`)
	sysRoot := strings.TrimRight(filepath.Clean(strings.ToLower(os.Getenv("SystemRoot"))), `\`)
	if sysRoot == "" {
		return false
	}
	if clean == sysRoot {
		return true
	}
	return clean == sysRoot+`\system32`
}

// buildHandler 组装文件服务：目录列表 / 断点续传 / 中文名均由 net/http 自带处理。
func buildHandler(root string, cors, quiet bool) http.Handler {
	var h http.Handler = http.FileServer(http.Dir(root))
	if cors {
		h = withCORS(h)
	}
	if !quiet {
		h = withAccessLog(h)
	}
	return h
}

func withCORS(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Access-Control-Allow-Origin", "*")
		w.Header().Set("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS")
		w.Header().Set("Access-Control-Allow-Headers", "*")
		w.Header().Set("Access-Control-Expose-Headers", "Content-Length, Content-Range, Accept-Ranges")
		if r.Method == http.MethodOptions {
			w.WriteHeader(http.StatusNoContent)
			return
		}
		next.ServeHTTP(w, r)
	})
}

func withAccessLog(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		rec := &responseRecorder{ResponseWriter: w}
		next.ServeHTTP(rec, r)

		status := rec.status
		if status == 0 {
			status = http.StatusOK
		}
		line := fmt.Sprintf("[%s] %3d %-9s %-6s %-4s %s",
			time.Now().Format("2006-01-02 15:04:05"),
			status,
			humanSize(rec.size),
			time.Since(start).Round(10*time.Microsecond),
			r.Method, r.URL.Path,
		)
		if host := remoteIP(r); host != "" {
			line += "  <- " + host
		}
		fmt.Println(line)
	})
}

type responseRecorder struct {
	http.ResponseWriter
	status int
	size   int64
}

func (r *responseRecorder) WriteHeader(code int) {
	if r.status == 0 {
		r.status = code
	}
	r.ResponseWriter.WriteHeader(code)
}

func (r *responseRecorder) Write(b []byte) (int, error) {
	if r.status == 0 {
		r.status = http.StatusOK
	}
	n, err := r.ResponseWriter.Write(b)
	r.size += int64(n)
	return n, err
}

func (r *responseRecorder) Flush() {
	if f, ok := r.ResponseWriter.(http.Flusher); ok {
		f.Flush()
	}
}

func (r *responseRecorder) Unwrap() http.ResponseWriter { return r.ResponseWriter }

func remoteIP(r *http.Request) string {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		return r.RemoteAddr
	}
	return host
}

func humanSize(n int64) string {
	const unit = 1024
	if n < unit {
		return fmt.Sprintf("%d B", n)
	}
	div, exp := int64(unit), 0
	for m := n / unit; m >= unit && exp < 3; m /= unit {
		div *= unit
		exp++
	}
	return fmt.Sprintf("%.1f %cB", float64(n)/float64(div), "KMGT"[exp])
}

func printBanner(root, host string, port int) {
	fmt.Printf("==================================================\n")
	fmt.Printf(" linkslot 文件服务器  v%s\n", version)
	fmt.Printf(" 根目录 : %s\n", root)
	fmt.Printf(" 系统   : %s/%s\n", runtime.GOOS, runtime.GOARCH)
	fmt.Printf("--------------------------------------------------\n")
	fmt.Printf(" 本机   : http://127.0.0.1:%d/\n", port)
	if host == "0.0.0.0" || host == "" || host == "::" {
		for _, ip := range lanIPs() {
			fmt.Printf(" 局域网 : http://%s:%d/\n", ip, port)
		}
	}
	fmt.Printf(" 停止   : Ctrl+C\n")
	fmt.Printf("==================================================\n\n")
}

// lanIPs 枚举可用的本机 IPv4 地址，方便手机 / 掌机访问。
func lanIPs() []string {
	var out []string
	ifaces, err := net.Interfaces()
	if err != nil {
		return out
	}
	for _, iface := range ifaces {
		if iface.Flags&net.FlagUp == 0 || iface.Flags&net.FlagLoopback != 0 {
			continue
		}
		addrs, err := iface.Addrs()
		if err != nil {
			continue
		}
		for _, a := range addrs {
			ipnet, ok := a.(*net.IPNet)
			if !ok {
				continue
			}
			ip4 := ipnet.IP.To4()
			if ip4 == nil || ip4.IsLoopback() || ip4.IsLinkLocalUnicast() {
				continue
			}
			out = append(out, ip4.String())
		}
	}
	return out
}

func openBrowser(url string) {
	var cmd *exec.Cmd
	switch runtime.GOOS {
	case "windows":
		cmd = exec.Command("cmd", "/c", "start", "", url)
	case "darwin":
		cmd = exec.Command("open", url)
	default:
		cmd = exec.Command("xdg-open", url)
	}
	if err := cmd.Start(); err == nil {
		_ = cmd.Process.Release()
	}
}

func fatal(err error) {
	fmt.Fprintf(os.Stderr, "\n[错误] %v\n", err)
	if shouldPauseOnError() {
		fmt.Print("\n按 Enter 键退出...")
		_, _ = bufio.NewReader(os.Stdin).ReadString('\n')
	}
	os.Exit(1)
}

// shouldPauseOnError 仅在「双击运行」（无参数且挂在控制台）时等待按键，
// 避免命令行 / 脚本调用时卡住。
func shouldPauseOnError() bool {
	if len(os.Args) > 1 {
		return false
	}
	fi, err := os.Stdin.Stat()
	return err == nil && fi.Mode()&os.ModeCharDevice != 0
}
