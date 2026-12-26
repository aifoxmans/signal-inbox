<view class="chat">
 <view class="brand" style="background:{{site.color || '#126559'}}"><image IF="{{site.logo}}" src="{{site.logo}}" mode="aspectFill" style="height:64rpx;width:64rpx;border-radius:50%;vertical-align:middle;margin-right:16rpx"/>{{site.name || l[0]}} · {{notice}}</view>
 <scroll-view class="messages" scroll-y="{{true}}" scroll-into-view="{{end}}">
  <button size="mini" IF="{{more}}" TAP="earlier">{{l[7]}}</button>
  <view class="line"><text>{{site.welcome || l[1]}}</text></view>
  <view FOR="{{messages}}" KEY="id" id="m{{item.id}}" class="line {{item.role}}">
   <text IF="{{item.role==='ai'}}">AI · </text>
   <image IF="{{item.src}}" src="{{item.src}}" mode="widthFix" style="width:100%"/>
   <text>{{item.text}}</text>
   <text IF="{{item.role==='visitor' && item.conversation===conversation && item.seq<=read}}"> · {{l[13]}}</text>
  </view>
 </scroll-view>
 <view class="bottom">
  <view IF="{{error || failed}}">{{error}}<button size="mini" TAP="retry">{{l[12]}}</button></view>
  <input IF="{{status==='offline'}}" placeholder="{{l[6]}}" INPUT="contact" value="{{contact}}"/>
  <view class="actions"><button size="mini" disabled="{{busy || !ready}}" TAP="photo">{{l[5]}}</button>
   <button IF="{{!status || status==='ai' || status==='closed'}}" size="mini" disabled="{{busy || !ready}}" TAP="human">{{l[4]}}</button></view>
  <view class="actions"><input placeholder="{{l[2]}}" value="{{text}}" INPUT="text" CONFIRM="send" confirm-type="send"/>
   <button size="mini" type="primary" disabled="{{busy || !ready}}" TAP="send">{{l[3]}}</button></view>
 </view>
</view>
