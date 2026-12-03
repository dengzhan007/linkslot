# linkslot-fileserver

极简 HTTP 文件服务器：把某个目录通过 HTTP 提供出去，默认监听 **9090** 端口。
单文件、纯 Go 标准库、无第三方依赖，编译产物约 6 MB。

产物：`D:\workspace\linkslot\artifacts\linkslot-fileserver.exe`

## 快速开始

- 双击 `linkslot-fileserver.exe`：以 exe 所在目录为根目录，监听 `http://0.0.0.0:9090/`。
- 命令行：

  ```powershell
  # 以当前目录为根
  D:\workspace\linkslot\artifacts\linkslot-fileserver.exe

  # 指定目录（也可以直接把文件夹拖到 exe 图标上）
  D:\workspace\linkslot\artifacts\linkslot-fileserver.exe -dir D:\games

  # 换端口 + 自动开浏览器
  D:\workspace\linkslot\artifacts\linkslot-fileserver.exe -port 8080 -open
  ```

启动后终端会打印本机地址与局域网地址，手机 / 掌机在同一 Wi-Fi 下用局域网地址即可访问。
按 `Ctrl+C` 停止。

## 参数

| 参数 | 默认值 | 说明 |
| --- | --- | --- |
| `-dir <目录>` | 当前目录（双击时为 exe 所在目录） | 服务根目录 |
| `-port <端口>` | `9090` | 监听端口 |
| `-host <地址>` | `0.0.0.0` | `0.0.0.0` 允许局域网访问；`127.0.0.1` 仅本机 |
| `-open` | 关闭 | 启动后自动用浏览器打开首页 |
| `-cors` | 关闭 | 允许跨域（`Access-Control-Allow-Origin: *`） |
| `-q` | 关闭 | 安静模式，不打印每个请求的访问日志 |
| `-version` | — | 显示版本号 |

位置参数同样可作为目录：`linkslot-fileserver.exe D:\games`。

## 功能

- 目录列表浏览、子目录跳转、中文文件名与中文路径（URL 编码自动处理）
- 大文件下载，支持 `Range` 断点续传（返回 `206 Partial Content`）
- 访问日志：状态码、大小、耗时、方法、路径、来源 IP
- 端口占用、目录不存在等错误有中文提示；双击运行出错时会停住等按键，不会一闪而过
- `Ctrl+C` 优雅退出

## 常见问题

- **局域网打不开**：Windows 防火墙首次会弹窗，选「允许访问」；或确认两台设备在同一网段。
- **端口被占用**：换端口 `-port 8081`，或用 `Get-NetTCPConnection -LocalPort 9090` 查占用进程。
- **根目录不对**：用 `-dir` 明确指定；从快捷方式启动时工作目录可能不是 exe 所在目录。

## 重新构建

需要 Go 1.21+（本机为 1.26）：

```powershell
cd D:\workspace\linkslot\tools\http-server
$env:CGO_ENABLED = "0"
go build -buildvcs=false -trimpath -ldflags "-s -w" -o D:\workspace\linkslot\artifacts\linkslot-fileserver.exe .
```

注意：`artifacts` 目录被 DSH 沙箱的写保护挡住时，构建会报 `Access is denied`，
需要在允许写入该目录的权限下执行（或先构建到普通目录再复制进去）。
