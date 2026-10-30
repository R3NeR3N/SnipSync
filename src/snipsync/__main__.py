"""入口。`python -m snipsync`、および PyInstaller の起動スクリプト。"""
import multiprocessing

if __name__ == "__main__":
    multiprocessing.freeze_support()          # EXE（PyInstaller）で、別のプロセスを起こすときに要る。無いと、窓が何枚も開く
    from snipsync.gui.app import main
    main()
