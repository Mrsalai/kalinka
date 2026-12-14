@echo off
setlocal
set "LARP_RIDGE_MESH32=1"
set "LARP_OBJECT_DIRECT=0"
set "LARP_COPY_SPARES=0"
set "LARP_FEED_ASYNC_KB=0"
set "LARP_SUBMIT_AHEAD=0"
set "LARP_RIDGE_REPLAY=0"
call "%~dp0play-ridge.cmd"
