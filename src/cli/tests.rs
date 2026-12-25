    use super::*;

    #[test]
    fn telegram_words_dispatch() {
        assert!(is_telegram_local_word("login"));
        assert!(is_telegram_local_word("download"));
        assert!(is_telegram_local_word("--help"));
        assert!(!is_telegram_local_word("pixel"));
    }

    #[test]
    fn cli_parses_exec_with_dash_args() {
        let cli = Cli::try_parse_from(["buffy", "exec", "phone", "--", "ls", "-la", "/sdcard"]).unwrap();
        match cli.command {
            Some(Command::Exec(a)) => {
                assert_eq!(a.device, "phone");
                assert_eq!(a.command, vec!["ls", "-la", "/sdcard"]);
            }
            other => panic!("comando inesperado: {other:?}"),
        }
    }

    #[test]
    fn connect_args_parse_as_default() {
        let cli = ConnectCli::try_parse_from(["buffy", "--name", "pixel", "--relay", "127.0.0.1:2222"]).unwrap();
        assert_eq!(cli.args.name.as_deref(), Some("pixel"));
        assert_eq!(cli.args.relay.as_deref(), Some("127.0.0.1:2222"));
    }
