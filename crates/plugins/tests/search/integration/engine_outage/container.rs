//! 按共享引擎容器的镜像、环境、命令、ulimit 与数据卷位置另起一个专用容器，发布到本机一个空闲端口。
//! 停机与冻结只作用于它，同一测试进程里连共享容器的其他用例不受影响；结束时连同匿名数据卷删除。

use serde_json::Value;
use std::process::Command;

#[derive(Clone, Copy, Debug)]
pub enum Fault {
    Stop,
    Pause,
}

pub struct Dedicated {
    name: String,
    shared_port: String,
    port: u16,
}

impl Dedicated {
    pub fn of(shared: &str) -> Self {
        let inspected: Value =
            serde_json::from_str(&docker(&["inspect", "--format", "{{json .}}", shared])).unwrap();
        let config = &inspected["Config"];
        let bindings = inspected["HostConfig"]["PortBindings"]
            .as_object()
            .expect("the shared container publishes a port");
        let (inner, binding) = bindings
            .iter()
            .next()
            .expect("the shared container publishes a port");
        let inner = inner.trim_end_matches("/tcp").to_owned();
        let shared_port = binding[0]["HostPort"].as_str().unwrap().to_owned();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let dedicated = Self {
            name: format!("{shared}-outage-{}", std::process::id()),
            shared_port,
            port,
        };
        dedicated.remove();
        let mut run: Vec<String> = ["run", "--detach", "--name", &dedicated.name, "--publish"]
            .map(str::to_owned)
            .into();
        run.push(format!("127.0.0.1:{port}:{inner}"));
        for variable in strings(&config["Env"]) {
            run.extend(["--env".to_owned(), variable]);
        }
        for limit in inspected["HostConfig"]["Ulimits"]
            .as_array()
            .into_iter()
            .flatten()
        {
            run.push("--ulimit".to_owned());
            run.push(format!(
                "{}={}:{}",
                limit["Name"].as_str().unwrap(),
                limit["Soft"],
                limit["Hard"]
            ));
        }
        for mount in inspected["Mounts"].as_array().into_iter().flatten() {
            run.extend([
                "--volume".to_owned(),
                mount["Destination"].as_str().unwrap().to_owned(),
            ]);
        }
        if let Some(user) = config["User"].as_str().filter(|user| !user.is_empty()) {
            run.extend(["--user".to_owned(), user.to_owned()]);
        }
        run.push(config["Image"].as_str().unwrap().to_owned());
        run.extend(strings(&config["Cmd"]));
        docker(&run.iter().map(String::as_str).collect::<Vec<_>>());
        dedicated
    }

    /// 共享容器的地址换成专用容器的端口，用户名、口令与路径不变。
    pub fn url(&self, shared_url: &str) -> String {
        let from = format!(":{}", self.shared_port);
        assert!(
            shared_url.contains(&from),
            "the shared URL does not use port {}",
            self.shared_port
        );
        shared_url.replacen(&from, &format!(":{}", self.port), 1)
    }

    pub fn inject(&self, fault: Fault) {
        let verb = match fault {
            Fault::Stop => "stop",
            Fault::Pause => "pause",
        };
        docker(&[verb, &self.name]);
    }

    pub fn restore(&self, fault: Fault) {
        let verb = match fault {
            Fault::Stop => "start",
            Fault::Pause => "unpause",
        };
        docker(&[verb, &self.name]);
    }

    /// 同名容器可能是上次中途退出的运行留下的，开始前与结束时都按名字删除。
    fn remove(&self) {
        let _ = Command::new("docker")
            .args(["rm", "--force", "--volumes", &self.name])
            .output();
    }
}

impl Drop for Dedicated {
    fn drop(&mut self) {
        self.remove();
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| item.as_str().unwrap().to_owned())
        .collect()
}

/// 参数里有引擎口令，失败时只报子命令与 docker 的 stderr。
fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {}: {}",
        args[0],
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}
